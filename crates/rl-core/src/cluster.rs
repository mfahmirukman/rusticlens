use std::collections::HashMap;

use kube::discovery::Discovery;
use kube::Client;
use tokio::sync::mpsc::Sender;
use tokio::sync::OnceCell;

use crate::config::{client_from_config, config_for_context, current_context_name, list_contexts};
use crate::containers::{list_pod_containers, ContainerInfo};
use crate::crd::{list_crd_instances, list_crds};
use crate::error::{Error, Result};
use crate::events::{list_events_for_resource, EventRow};
use crate::helm::list_helm_releases;
use crate::metrics::{list_pod_metrics, PodMetricSummary};
use crate::ops;
use crate::plugin_loader::{load_manifest_plugins, write_example_manifest_if_missing};
use crate::plugins::{LoggingPlugin, PluginRegistry};
use crate::resources::{CrdTarget, ResourceKind};
use crate::settings::{
    load_settings, pick_namespace_for_context, remember_namespace_for_context, save_settings,
};
use crate::store::{
    client_snapshot, install_client, shared_client, ResourceSnapshot, SharedClient, WatchController,
};

/// Manages cluster connection, namespace selection, and resource watches.
pub struct ClusterManager {
    context: String,
    client: SharedClient,
    namespace: String,
    watch: WatchController,
    crd_targets: Vec<CrdTarget>,
    selected_crd: Option<CrdTarget>,
    plugins: PluginRegistry,
    crd_cache: HashMap<String, Vec<CrdTarget>>,
    /// Cached API discovery for server-side apply; reset on context switch.
    discovery: OnceCell<Discovery>,
}

fn auth_hint(err: kube::Error) -> Error {
    Error::Message(format!(
        "{err}. If this cluster authenticates with an interactive exec plugin \
         (Teleport/OIDC), run `tsh login` (or equivalent) first — the TUI disables \
         interactive credential prompts."
    ))
}

fn build_plugin_registry() -> PluginRegistry {
    let mut plugins = PluginRegistry::new();
    plugins.register(Box::new(LoggingPlugin));
    write_example_manifest_if_missing();
    load_manifest_plugins(&mut plugins);
    plugins
}

impl ClusterManager {
    /// Connect using saved settings or current kubeconfig context.
    pub async fn connect_default(active_kind: ResourceKind) -> Result<Self> {
        let settings = load_settings();
        let contexts = list_contexts()?;
        let context = settings
            .last_context
            .filter(|c| contexts.iter().any(|ctx| ctx == c))
            .or_else(|| current_context_name().ok().flatten())
            .or_else(|| contexts.first().cloned())
            .ok_or(Error::NoActiveContext)?;

        Self::connect(&context, active_kind).await
    }

    /// Connect to a specific kubeconfig context.
    pub async fn connect(context: &str, active_kind: ResourceKind) -> Result<Self> {
        let config = config_for_context(context).await?;
        let client = client_from_config(config).map_err(auth_hint)?;
        let namespaces = Self::list_namespaces_best_effort(&client).await;
        let namespace = pick_namespace_for_context(context, &namespaces);

        let plugins = build_plugin_registry();

        let crd_targets = list_crds(&client).await.unwrap_or_default();

        let mut manager = Self {
            context: context.to_string(),
            client: shared_client(client),
            namespace,
            watch: WatchController::new(),
            crd_targets,
            selected_crd: None,
            plugins,
            crd_cache: HashMap::new(),
            discovery: OnceCell::new(),
        };
        manager
            .crd_cache
            .insert(context.to_string(), manager.crd_targets.clone());
        remember_namespace_for_context(context, &manager.namespace);
        manager.plugins.notify_connected(context);
        manager.set_active_kind(active_kind).await?;
        Ok(manager)
    }

    pub fn context(&self) -> &str {
        &self.context
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub fn client(&self) -> Client {
        client_snapshot(&self.client)
    }

    pub fn crd_targets(&self) -> &[CrdTarget] {
        &self.crd_targets
    }

    pub fn selected_crd(&self) -> Option<&CrdTarget> {
        self.selected_crd.as_ref()
    }

    pub fn set_selected_crd(&mut self, target: Option<CrdTarget>) {
        self.selected_crd = target;
    }

    pub async fn switch_context(&mut self, context: &str, active_kind: ResourceKind) -> Result<()> {
        let config = config_for_context(context).await?;
        let client = client_from_config(config).map_err(auth_hint)?;
        let namespaces = Self::list_namespaces_best_effort(&client).await;
        let namespace = pick_namespace_for_context(context, &namespaces);

        self.plugins.notify_disconnected(&self.context);
        self.watch.stop_all().await;
        install_client(&self.client, client);
        self.discovery = OnceCell::new();
        self.context = context.to_string();
        self.namespace = namespace;
        self.selected_crd = None;

        if let Some(cached) = self.crd_cache.get(context).cloned() {
            self.crd_targets = cached;
        } else {
            self.crd_targets = list_crds(&self.client()).await.unwrap_or_default();
            self.crd_cache
                .insert(context.to_string(), self.crd_targets.clone());
        }

        self.plugins.notify_connected(context);
        remember_namespace_for_context(context, &self.namespace);
        self.set_active_kind(active_kind).await
    }

    pub async fn set_namespace(
        &mut self,
        namespace: String,
        active_kind: ResourceKind,
    ) -> Result<()> {
        if namespace == self.namespace {
            return Ok(());
        }
        self.watch.stop_all().await;
        self.namespace = namespace.clone();
        remember_namespace_for_context(&self.context, &self.namespace);
        self.set_active_kind(active_kind).await
    }

    pub async fn set_active_kind(&mut self, kind: ResourceKind) -> Result<()> {
        self.watch
            .ensure_only_kind(
                self.client.clone(),
                self.context.clone(),
                self.namespace.clone(),
                kind,
            )
            .await?;
        // Helm releases are fetched on demand by `list_rows` (non-watch kind). We
        // deliberately do NOT call `list_initial_rows` here — that blocked the input
        // loop on a network call whose result was discarded. The TUI loads Helm rows
        // in a background task via `load_kind_rows_async`.
        Ok(())
    }

    pub async fn list_contexts() -> Result<Vec<String>> {
        list_contexts()
    }

    pub async fn list_namespaces(&self) -> Result<Vec<String>> {
        Self::list_namespaces_for(&self.client()).await
    }

    /// List namespaces without a manager lock (for background refresh tasks).
    pub async fn list_namespaces_for(client: &Client) -> Result<Vec<String>> {
        ops::list_namespaces(client).await
    }

    pub fn snapshot(&self, kind: ResourceKind) -> ResourceSnapshot {
        self.watch.snapshot(kind)
    }

    pub fn revision(&self, kind: ResourceKind) -> u64 {
        self.watch.revision(kind)
    }

    pub fn drain_watch_events(&self) -> Vec<String> {
        self.watch.drain_events()
    }

    /// Notify plugins that the current context is being left (used on quit).
    pub fn notify_disconnected(&self) {
        self.plugins.notify_disconnected(&self.context);
    }

    pub async fn list_rows(&self, kind: ResourceKind) -> Result<Vec<crate::ResourceRow>> {
        if kind.uses_watch() {
            return Ok(self.watch.snapshot(kind).rows);
        }
        Self::list_rows_in_scope(
            &self.client(),
            &self.namespace,
            kind,
            self.selected_crd.as_ref(),
        )
        .await
    }

    /// Clone the state needed to list Helm/CRD rows so callers can drop the
    /// manager lock before the network call.
    pub fn list_scope(&self) -> (Client, String, Option<CrdTarget>) {
        (
            self.client(),
            self.namespace.clone(),
            self.selected_crd.clone(),
        )
    }

    /// List non-watch rows (Helm releases, CRD instances) without a manager lock.
    pub async fn list_rows_in_scope(
        client: &Client,
        namespace: &str,
        kind: ResourceKind,
        selected_crd: Option<&CrdTarget>,
    ) -> Result<Vec<crate::ResourceRow>> {
        match kind {
            ResourceKind::HelmRelease => list_helm_releases(client, namespace).await,
            ResourceKind::Crd => match selected_crd {
                Some(target) => list_crd_instances(client, namespace, target).await,
                None => Ok(Vec::new()),
            },
            _ => Ok(Vec::new()),
        }
    }

    /// Rebuild the API client from the current kubeconfig, re-running exec
    /// credential plugins (Teleport/OIDC). kube-rs caches an exec token until
    /// its `expirationTimestamp`, so a client created before the backing `tsh`
    /// session closed keeps presenting a revoked-but-unexpired credential
    /// forever — even after `tsh login` renewed the session.
    pub async fn renew_client(&mut self) -> Result<()> {
        let config = config_for_context(&self.context).await?;
        let client = client_from_config(config).map_err(auth_hint)?;
        install_client(&self.client, client);
        self.discovery = OnceCell::new();
        Ok(())
    }

    pub async fn refresh_watch(&mut self, kind: ResourceKind) -> Result<()> {
        // Explicit refresh always re-reads credentials first, then restarts
        // the watch so it runs on the fresh client.
        self.renew_client().await?;
        self.watch.stop_all().await;
        if kind.uses_watch() {
            self.watch
                .start_kind(
                    self.client.clone(),
                    self.context.clone(),
                    self.namespace.clone(),
                    kind,
                )
                .await?;
        }
        Ok(())
    }

    /// Revealed YAML — used by the edit flow so saving preserves secret data.
    pub async fn resource_yaml(&self, kind: ResourceKind, name: &str) -> Result<String> {
        ops::get_resource_yaml(
            &self.client(),
            &self.namespace,
            kind,
            name,
            self.selected_crd.as_ref(),
            true,
        )
        .await
    }

    /// Masked YAML — used by describe so Secrets are not displayed in the clear.
    pub async fn resource_yaml_masked(&self, kind: ResourceKind, name: &str) -> Result<String> {
        let reveal = matches!(
            std::env::var("RUSTICLENS_REVEAL_SECRETS").as_deref(),
            Ok("1" | "true" | "TRUE" | "yes" | "YES")
        );
        ops::get_resource_yaml(
            &self.client(),
            &self.namespace,
            kind,
            name,
            self.selected_crd.as_ref(),
            reveal,
        )
        .await
    }

    pub async fn delete_resource(&self, kind: ResourceKind, name: &str, force: bool) -> Result<()> {
        ops::delete_resource(
            &self.client(),
            &self.namespace,
            kind,
            name,
            self.selected_crd.as_ref(),
            force,
        )
        .await
    }

    pub async fn trigger_cronjob(&self, name: &str, job_name: Option<&str>) -> Result<()> {
        ops::trigger_cronjob(&self.client(), &self.namespace, name, job_name).await
    }

    pub async fn set_cronjob_suspended(&self, name: &str, suspend: bool) -> Result<()> {
        ops::set_cronjob_suspended(&self.client(), &self.namespace, name, suspend).await
    }

    pub async fn restart_deployment(&self, name: &str) -> Result<()> {
        ops::restart_deployment(&self.client(), &self.namespace, name).await
    }

    pub async fn restart_statefulset(&self, name: &str) -> Result<()> {
        ops::restart_statefulset(&self.client(), &self.namespace, name).await
    }

    pub async fn restart_daemonset(&self, name: &str) -> Result<()> {
        ops::restart_daemonset(&self.client(), &self.namespace, name).await
    }

    pub async fn scale_deployment(&self, name: &str, replicas: i32) -> Result<()> {
        ops::scale_deployment(&self.client(), &self.namespace, name, replicas).await
    }

    pub async fn scale_statefulset(&self, name: &str, replicas: i32) -> Result<()> {
        ops::scale_statefulset(&self.client(), &self.namespace, name, replicas).await
    }

    pub async fn scale_replicaset(&self, name: &str, replicas: i32) -> Result<()> {
        ops::scale_replicaset(&self.client(), &self.namespace, name, replicas).await
    }

    pub async fn apply_yaml(&self, yaml: &str) -> Result<Vec<String>> {
        let discovery = self
            .discovery
            .get_or_try_init(|| async { Discovery::new(self.client()).run().await })
            .await
            .map_err(Error::from)?;
        // Server-side apply without `force`: surface field-manager conflicts
        // instead of silently clobbering fields owned by another controller.
        ops::apply_yaml(&self.client(), &self.namespace, yaml, discovery, false).await
    }

    pub async fn fetch_dashboard(&self) -> Result<crate::ClusterDashboard> {
        crate::dashboard::fetch_cluster_dashboard(&self.client()).await
    }

    pub async fn fetch_pod_logs_tail(
        &self,
        pod_name: &str,
        container: Option<&str>,
        timestamps: bool,
        tail_lines: i64,
    ) -> Result<Vec<String>> {
        ops::fetch_pod_logs_tail(
            &self.client(),
            &self.namespace,
            pod_name,
            container,
            timestamps,
            tail_lines,
        )
        .await
    }

    pub async fn fetch_pod_logs_since(
        &self,
        pod_name: &str,
        container: Option<&str>,
        since_time: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<String>> {
        ops::fetch_pod_logs_since(
            &self.client(),
            &self.namespace,
            pod_name,
            container,
            since_time,
        )
        .await
    }

    pub async fn resource_events(&self, kind: ResourceKind, name: &str) -> Result<Vec<EventRow>> {
        list_events_for_resource(&self.client(), &self.namespace, kind.api_kind(), name).await
    }

    pub async fn pod_containers(&self, pod_name: &str) -> Result<Vec<ContainerInfo>> {
        list_pod_containers(&self.client(), &self.namespace, pod_name).await
    }

    pub async fn pods_for_service(&self, service_name: &str) -> Result<ops::ServicePods> {
        ops::list_pods_for_service(&self.client(), &self.namespace, service_name).await
    }

    pub async fn pod_metrics(&self) -> Result<Vec<PodMetricSummary>> {
        list_pod_metrics(&self.client(), &self.namespace).await
    }

    pub fn persist_settings(&self, kind: ResourceKind, container: Option<&str>) {
        let mut settings = crate::settings::load_settings();
        settings.last_context = Some(self.context.clone());
        settings.last_namespace = Some(self.namespace.clone());
        settings
            .context_namespaces
            .insert(self.context.clone(), self.namespace.clone());
        settings.last_kind = Some(kind.label().to_string());
        settings.last_container = container.map(str::to_string);
        let _ = save_settings(&settings);
    }

    pub fn spawn_log_stream(
        &self,
        pod_name: String,
        container: Option<String>,
        timestamps: bool,
        tx: Sender<String>,
        err_tx: Sender<String>,
    ) -> tokio::task::JoinHandle<()> {
        let client = self.client();
        let namespace = self.namespace.clone();
        tokio::spawn(async move {
            if let Err(err) = ops::stream_pod_logs(
                &client,
                &namespace,
                &pod_name,
                container.as_deref(),
                timestamps,
                tx,
            )
            .await
            {
                let message = format!("Log stream error: {}", err.user_message());
                tracing::warn!("{message}");
                let _ = err_tx.send(message).await;
            }
        })
    }

    pub fn spawn_multi_pod_log_stream(
        &self,
        pod_names: Vec<String>,
        timestamps: bool,
        tx: Sender<String>,
        err_tx: Sender<String>,
    ) -> tokio::task::JoinHandle<()> {
        let client = self.client();
        let namespace = self.namespace.clone();
        tokio::spawn(async move {
            if let Err(err) =
                ops::poll_multi_pod_logs(&client, &namespace, pod_names, timestamps, tx).await
            {
                let message = format!("Log poll error: {}", err.user_message());
                tracing::warn!("{message}");
                let _ = err_tx.send(message).await;
            }
        })
    }

    async fn list_namespaces_best_effort(client: &Client) -> Vec<String> {
        match ops::list_namespaces(client).await {
            Ok(namespaces) => namespaces,
            Err(err) => {
                tracing::warn!(
                    "namespace list failed during context setup: {}",
                    err.user_message()
                );
                Vec::new()
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Renewing must re-run the kubeconfig exec credential plugin. kube-rs
    /// caches exec tokens until their expiry, so reusing the old `Client`
    /// keeps a revoked Teleport/OIDC credential alive after `tsh` session
    /// changes; a new `Client` from fresh config is the recovery path.
    #[tokio::test]
    async fn renew_client_reruns_exec_plugin() {
        let _env = crate::config::ENV_LOCK.lock().await;
        let dir = std::env::temp_dir().join(format!(
            "rusticlens-renew-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let count = dir.join("count");
        let plugin = dir.join("plugin.sh");
        std::fs::write(
            &plugin,
            format!(
                "#!/bin/sh\nn=0; [ -f {c} ] && n=$(cat {c})\nn=$((n+1)); echo $n > {c}\nexp=$(date -u -d '+1 hour' +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -v+1H +%Y-%m-%dT%H:%M:%SZ)\nprintf '{{\"apiVersion\":\"client.authentication.k8s.io/v1\",\"kind\":\"ExecCredential\",\"status\":{{\"token\":\"tok-%s\",\"expirationTimestamp\":\"%s\"}}}}' \"$n\" \"$exp\"\n",
                c = count.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let kubeconfig = dir.join("config");
        std::fs::write(
            &kubeconfig,
            format!(
                "apiVersion: v1\nkind: Config\ncurrent-context: tst\nclusters:\n- name: c\n  cluster:\n    server: http://127.0.0.1:1\ncontexts:\n- name: tst\n  context:\n    cluster: c\n    user: u\nusers:\n- name: u\n  user:\n    exec:\n      apiVersion: client.authentication.k8s.io/v1\n      command: {}\n",
                plugin.display()
            ),
        )
        .unwrap();

        let prev = std::env::var_os("KUBECONFIG");
        std::env::set_var("KUBECONFIG", &kubeconfig);
        let config = config_for_context("tst").await.unwrap();
        let client = Client::try_from(config).unwrap();
        let mut manager = ClusterManager {
            context: "tst".into(),
            client: shared_client(client),
            namespace: "default".into(),
            watch: WatchController::new(),
            crd_targets: Vec::new(),
            selected_crd: None,
            plugins: PluginRegistry::new(),
            crd_cache: HashMap::new(),
            discovery: OnceCell::new(),
        };
        let before: usize = std::fs::read_to_string(&count)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        manager.renew_client().await.unwrap();
        let mid: usize = std::fs::read_to_string(&count)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        manager.renew_client().await.unwrap();
        let after: usize = std::fs::read_to_string(&count)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        match prev {
            Some(v) => std::env::set_var("KUBECONFIG", v),
            None => std::env::remove_var("KUBECONFIG"),
        }
        let _ = std::fs::remove_dir_all(&dir);
        // kube-rs invokes the plugin more than once while building a client;
        // what matters is that every renew re-runs it.
        assert!(
            before >= 1,
            "plugin never ran while building initial client"
        );
        assert!(mid > before, "first renew did not re-run exec plugin");
        assert!(after > mid, "second renew did not re-run exec plugin");
        assert_eq!(manager.context(), "tst");
    }
}
