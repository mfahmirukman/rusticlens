use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, RwLock};

use futures::stream::BoxStream;
use futures::StreamExt;
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, ReplicaSet, StatefulSet};
use k8s_openapi::api::autoscaling::v1::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{ConfigMap, Namespace, Node, Pod, Secret, Service};
use k8s_openapi::api::networking::v1::Ingress;
use kube::api::{Api, ListParams};
use kube::runtime::watcher::{watcher, Config as WatchConfig, Event};
use kube::Client;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::error::Result;
use crate::helm;
use crate::kinds_ext;
use crate::resources::{format_age, pod_ready_string, ResourceKind, ResourceRow};

/// Client shared between `ClusterManager` and its watch tasks so an auth
/// failure can renew credentials in the watcher and immediately expose the
/// fresh client to every manager operation.
pub(crate) type SharedClient = Arc<std::sync::RwLock<Client>>;

pub(crate) fn shared_client(client: Client) -> SharedClient {
    Arc::new(std::sync::RwLock::new(client))
}

pub(crate) fn client_snapshot(client: &SharedClient) -> Client {
    client
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

pub(crate) fn install_client(shared: &SharedClient, client: Client) {
    *shared
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = client;
}

#[derive(Clone, Default)]
struct AuthSignal {
    notify: Arc<tokio::sync::Notify>,
}

impl AuthSignal {
    fn trigger(&self) {
        // notify_one stores a permit if nobody is awaiting yet.
        self.notify.notify_one();
    }
}

tokio::task_local! {
    static AUTH_SIGNAL: AuthSignal;
}

fn is_auth_response(resp: &kube::core::ErrorResponse) -> bool {
    // RBAC denials are 403/Forbidden and renewing credentials cannot fix them.
    // Non-Forbidden 403s (e.g. front proxies) can still mean an expired credential.
    resp.code == 401 || (resp.code == 403 && !resp.reason.eq_ignore_ascii_case("Forbidden"))
}

fn is_auth_error(err: &kube::Error) -> bool {
    matches!(err, kube::Error::Api(resp) if is_auth_response(resp))
}

fn watcher_auth_error(err: &kube::runtime::watcher::Error) -> bool {
    use kube::runtime::watcher::Error as W;
    match err {
        W::InitialListFailed(e) | W::WatchStartFailed(e) | W::WatchFailed(e) => is_auth_error(e),
        W::WatchError(resp) => is_auth_response(resp),
        W::NoResourceVersion => false,
    }
}

/// Log a watch error and, if it is an auth failure, wake the owning watch
/// task so it can re-run the kubeconfig exec plugin (e.g. renewed `tsh`).
pub(crate) fn note_watch_error(err: &kube::runtime::watcher::Error) {
    tracing::warn!(error = %err, "kubernetes watch error");
    if watcher_auth_error(err) {
        let _ = AUTH_SIGNAL.try_with(AuthSignal::trigger);
    }
}

/// Snapshot of resources for UI rendering.
#[derive(Debug, Clone, Default)]
pub struct ResourceSnapshot {
    pub rows: Vec<ResourceRow>,
    pub revision: u64,
}

#[derive(Default)]
struct StoreState {
    pods: Vec<ResourceRow>,
    deployments: Vec<ResourceRow>,
    statefulsets: Vec<ResourceRow>,
    daemonsets: Vec<ResourceRow>,
    replicasets: Vec<ResourceRow>,
    jobs: Vec<ResourceRow>,
    cronjobs: Vec<ResourceRow>,
    hpas: Vec<ResourceRow>,
    services: Vec<ResourceRow>,
    ingresses: Vec<ResourceRow>,
    configmaps: Vec<ResourceRow>,
    secrets: Vec<ResourceRow>,
    namespaces: Vec<ResourceRow>,
    nodes: Vec<ResourceRow>,
    networkpolicies: Vec<ResourceRow>,
    pvcs: Vec<ResourceRow>,
    storageclasses: Vec<ResourceRow>,
    roles: Vec<ResourceRow>,
    rolebindings: Vec<ResourceRow>,
    clusterroles: Vec<ResourceRow>,
    clusterrolebindings: Vec<ResourceRow>,
    /// Per-kind revision so an update to one kind does not force the active kind
    /// to re-clone its rows.
    revisions: HashMap<ResourceKind, u64>,
}

struct KindWatch {
    cancel_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

/// Namespace-scoped watchers with bounded in-memory stores.
pub struct WatchController {
    state: Arc<RwLock<StoreState>>,
    watches: HashMap<ResourceKind, KindWatch>,
    /// Background watch transitions the UI should surface (restart/ended).
    events: Arc<Mutex<VecDeque<String>>>,
}

impl WatchController {
    pub fn new() -> Self {
        Self {
            state: Arc::new(RwLock::new(StoreState::default())),
            watches: HashMap::new(),
            events: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    /// Drain pending watch events for the status/notification area.
    pub fn drain_events(&self) -> Vec<String> {
        match self.events.lock() {
            Ok(mut events) => events.drain(..).collect(),
            Err(poisoned) => poisoned.into_inner().drain(..).collect(),
        }
    }

    pub async fn ensure_only_kind(
        &mut self,
        client: SharedClient,
        context: String,
        namespace: String,
        kind: ResourceKind,
    ) -> Result<()> {
        let to_stop: Vec<ResourceKind> = self
            .watches
            .keys()
            .copied()
            .filter(|k| *k != kind)
            .collect();
        for k in to_stop {
            self.stop_kind(k).await;
        }
        if kind.uses_watch() {
            self.start_kind(client, context, namespace, kind).await?;
        }
        Ok(())
    }

    pub async fn start_kind(
        &mut self,
        client: SharedClient,
        context: String,
        namespace: String,
        kind: ResourceKind,
    ) -> Result<()> {
        if !kind.uses_watch() || self.watches.contains_key(&kind) {
            return Ok(());
        }

        let (cancel_tx, cancel_rx) = watch::channel(false);
        let state = Arc::clone(&self.state);
        let events = Arc::clone(&self.events);
        let task = spawn_kind_watch(client, context, namespace, kind, state, cancel_rx, events);
        self.watches.insert(kind, KindWatch { cancel_tx, task });
        Ok(())
    }

    pub async fn stop_kind(&mut self, kind: ResourceKind) {
        if let Some(w) = self.watches.remove(&kind) {
            let _ = w.cancel_tx.send(true);
            w.task.abort();
        }
        // Free rows for a kind we no longer watch. Without this, every visited
        // kind/namespace accumulated another Vec<ResourceRow> for the session.
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        apply_rows(&mut guard, kind, Vec::new());
        *guard.revisions.entry(kind).or_insert(0) += 1;
    }

    pub async fn stop_all(&mut self) {
        let kinds: Vec<ResourceKind> = ResourceKind::ALL
            .iter()
            .copied()
            .filter(|kind| kind.uses_watch())
            .collect();
        for kind in kinds {
            self.stop_kind(kind).await;
        }
    }

    pub fn snapshot(&self, kind: ResourceKind) -> ResourceSnapshot {
        let guard = self
            .state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let rows = rows_for_kind(&guard, kind);
        ResourceSnapshot {
            rows,
            revision: *guard.revisions.get(&kind).unwrap_or(&0),
        }
    }

    /// Cheap revision check so callers can skip cloning rows when nothing changed.
    pub fn revision(&self, kind: ResourceKind) -> u64 {
        let guard = self
            .state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard.revisions.get(&kind).unwrap_or(&0)
    }
}

impl Default for WatchController {
    fn default() -> Self {
        Self::new()
    }
}

fn rows_for_kind(guard: &StoreState, kind: ResourceKind) -> Vec<ResourceRow> {
    match kind {
        ResourceKind::Pod => guard.pods.clone(),
        ResourceKind::Deployment => guard.deployments.clone(),
        ResourceKind::StatefulSet => guard.statefulsets.clone(),
        ResourceKind::DaemonSet => guard.daemonsets.clone(),
        ResourceKind::ReplicaSet => guard.replicasets.clone(),
        ResourceKind::Job => guard.jobs.clone(),
        ResourceKind::CronJob => guard.cronjobs.clone(),
        ResourceKind::HorizontalPodAutoscaler => guard.hpas.clone(),
        ResourceKind::Service => guard.services.clone(),
        ResourceKind::Ingress => guard.ingresses.clone(),
        ResourceKind::ConfigMap => guard.configmaps.clone(),
        ResourceKind::Secret => guard.secrets.clone(),
        ResourceKind::Namespace => guard.namespaces.clone(),
        ResourceKind::Node => guard.nodes.clone(),
        ResourceKind::NetworkPolicy => guard.networkpolicies.clone(),
        ResourceKind::PersistentVolumeClaim => guard.pvcs.clone(),
        ResourceKind::StorageClass => guard.storageclasses.clone(),
        ResourceKind::Role => guard.roles.clone(),
        ResourceKind::RoleBinding => guard.rolebindings.clone(),
        ResourceKind::ClusterRole => guard.clusterroles.clone(),
        ResourceKind::ClusterRoleBinding => guard.clusterrolebindings.clone(),
        ResourceKind::HelmRelease | ResourceKind::Crd => Vec::new(),
    }
}

fn apply_rows(guard: &mut StoreState, kind: ResourceKind, rows: Vec<ResourceRow>) {
    match kind {
        ResourceKind::Pod => guard.pods = rows,
        ResourceKind::Deployment => guard.deployments = rows,
        ResourceKind::StatefulSet => guard.statefulsets = rows,
        ResourceKind::DaemonSet => guard.daemonsets = rows,
        ResourceKind::ReplicaSet => guard.replicasets = rows,
        ResourceKind::Job => guard.jobs = rows,
        ResourceKind::CronJob => guard.cronjobs = rows,
        ResourceKind::HorizontalPodAutoscaler => guard.hpas = rows,
        ResourceKind::Service => guard.services = rows,
        ResourceKind::Ingress => guard.ingresses = rows,
        ResourceKind::ConfigMap => guard.configmaps = rows,
        ResourceKind::Secret => guard.secrets = rows,
        ResourceKind::Namespace => guard.namespaces = rows,
        ResourceKind::Node => guard.nodes = rows,
        ResourceKind::NetworkPolicy => guard.networkpolicies = rows,
        ResourceKind::PersistentVolumeClaim => guard.pvcs = rows,
        ResourceKind::StorageClass => guard.storageclasses = rows,
        ResourceKind::Role => guard.roles = rows,
        ResourceKind::RoleBinding => guard.rolebindings = rows,
        ResourceKind::ClusterRole => guard.clusterroles = rows,
        ResourceKind::ClusterRoleBinding => guard.clusterrolebindings = rows,
        ResourceKind::HelmRelease | ResourceKind::Crd => {}
    }
}

fn spawn_kind_watch(
    client: SharedClient,
    context: String,
    namespace: String,
    kind: ResourceKind,
    state: Arc<RwLock<StoreState>>,
    cancel_rx: watch::Receiver<bool>,
    events: Arc<Mutex<VecDeque<String>>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut cancel_rx = cancel_rx;
        let mut backoff = std::time::Duration::from_secs(1);
        let mut auth_backoff = std::time::Duration::from_secs(1);
        loop {
            let snapshot = client_snapshot(&client);
            let signal = AuthSignal::default();
            let end = AUTH_SIGNAL
                .scope(signal.clone(), async {
                    let Some(stream) = stream_for_kind(&snapshot, &namespace, kind) else {
                        return StreamEnd::Stopped;
                    };
                    run_kind_stream(stream, &state, kind, &mut cancel_rx, &signal).await
                })
                .await;
            if *cancel_rx.borrow() {
                return;
            }
            match end {
                StreamEnd::Stopped => return,
                StreamEnd::AuthFailed { progressed } => {
                    if progressed {
                        auth_backoff = std::time::Duration::from_secs(1);
                    }
                    tracing::warn!(
                        kind = ?kind,
                        context = %context,
                        "kubernetes watch auth failed; renewing credentials in {:?}",
                        auth_backoff
                    );
                    push_event(
                        &events,
                        format!("watch for {kind:?} unauthorized; renewing credentials"),
                    );
                    // Renew until it works or the watch is cancelled. The wait
                    // also rate-limits repeated `tsh` exec invocations while the
                    // session is still logged out.
                    loop {
                        tokio::select! {
                            _ = tokio::time::sleep(auth_backoff) => {}
                            changed = cancel_rx.changed() => {
                                if changed.is_err() || *cancel_rx.borrow() {
                                    return;
                                }
                            }
                        }
                        auth_backoff = (auth_backoff * 2).min(std::time::Duration::from_secs(60));
                        match renew_client_for(&context).await {
                            Ok(new_client) => {
                                install_client(&client, new_client);
                                backoff = std::time::Duration::from_secs(1);
                                tracing::info!(context = %context, kind = ?kind, "credentials renewed; restarting watch");
                                push_event(
                                    &events,
                                    format!("credentials renewed; watch for {kind:?} restarted"),
                                );
                                break;
                            }
                            Err(err) => {
                                tracing::warn!(
                                    kind = ?kind,
                                    error = %err,
                                    "credential renewal failed; retrying in {:?}",
                                    auth_backoff
                                );
                                push_event(&events, format!("credential renewal failed: {err}"));
                            }
                        }
                    }
                    continue;
                }
                StreamEnd::Ended { progressed } => {
                    if progressed {
                        backoff = std::time::Duration::from_secs(1);
                    }
                    tracing::warn!(
                        kind = ?kind,
                        "kubernetes watch stream ended; restarting in {:?}",
                        backoff
                    );
                    push_event(
                        &events,
                        format!("watch for {:?} restarted (stream ended)", kind),
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        changed = cancel_rx.changed() => {
                            if changed.is_err() || *cancel_rx.borrow() {
                                return;
                            }
                        }
                    }
                    backoff = (backoff * 2).min(std::time::Duration::from_secs(30));
                }
            }
        }
    })
}

async fn renew_client_for(context: &str) -> std::result::Result<Client, String> {
    let config = crate::config::config_for_context(context)
        .await
        .map_err(|err| err.user_message())?;
    crate::config::client_from_config(config).map_err(|err| format!("{err}"))
}

fn push_event(events: &Arc<Mutex<VecDeque<String>>>, message: String) {
    if let Ok(mut events) = events.lock() {
        events.push_back(message);
        while events.len() > 100 {
            events.pop_front();
        }
    }
}

enum StreamEnd {
    Stopped,
    AuthFailed { progressed: bool },
    Ended { progressed: bool },
}

/// Drive one watch stream until it ends, is cancelled, or hits an auth error.
async fn run_kind_stream(
    stream: BoxStream<'static, Vec<ResourceRow>>,
    state: &Arc<RwLock<StoreState>>,
    kind: ResourceKind,
    cancel_rx: &mut watch::Receiver<bool>,
    auth: &AuthSignal,
) -> StreamEnd {
    let mut stream = stream;
    let mut progressed = false;
    loop {
        tokio::select! {
            changed = cancel_rx.changed() => {
                if changed.is_err() || *cancel_rx.borrow() {
                    return StreamEnd::Stopped;
                }
            }
            _ = auth.notify.notified() => {
                return StreamEnd::AuthFailed { progressed };
            }
            rows = stream.next() => {
                match rows {
                    Some(rows) => {
                        let mut guard = state
                            .write()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        apply_rows(&mut guard, kind, rows);
                        *guard.revisions.entry(kind).or_insert(0) += 1;
                        progressed = true;
                    }
                    None => return StreamEnd::Ended { progressed },
                }
            }
        }
    }
}

fn stream_for_kind(
    client: &Client,
    namespace: &str,
    kind: ResourceKind,
) -> Option<BoxStream<'static, Vec<ResourceRow>>> {
    let ns = namespace.to_string();
    Some(match kind {
        ResourceKind::Pod => Box::pin(watch_pods(client.clone(), ns)),
        ResourceKind::Deployment => Box::pin(watch_deployments(client.clone(), ns)),
        ResourceKind::StatefulSet => Box::pin(watch_statefulsets(client.clone(), ns)),
        ResourceKind::DaemonSet => Box::pin(kinds_ext::watch_daemonsets(client.clone(), ns)),
        ResourceKind::ReplicaSet => Box::pin(kinds_ext::watch_replicasets(client.clone(), ns)),
        ResourceKind::Job => Box::pin(watch_jobs(client.clone(), ns)),
        ResourceKind::CronJob => Box::pin(watch_cronjobs(client.clone(), ns)),
        ResourceKind::HorizontalPodAutoscaler => {
            Box::pin(kinds_ext::watch_hpas(client.clone(), ns))
        }
        ResourceKind::Service => Box::pin(watch_services(client.clone(), ns)),
        ResourceKind::Ingress => Box::pin(watch_ingresses(client.clone(), ns)),
        ResourceKind::ConfigMap => Box::pin(watch_configmaps(client.clone(), ns)),
        ResourceKind::Secret => Box::pin(watch_secrets(client.clone(), ns)),
        ResourceKind::Namespace => Box::pin(watch_namespaces(client.clone())),
        ResourceKind::Node => Box::pin(watch_nodes(client.clone())),
        ResourceKind::NetworkPolicy => {
            Box::pin(kinds_ext::watch_networkpolicies(client.clone(), ns))
        }
        ResourceKind::PersistentVolumeClaim => Box::pin(kinds_ext::watch_pvcs(client.clone(), ns)),
        ResourceKind::StorageClass => Box::pin(kinds_ext::watch_storageclasses(client.clone())),
        ResourceKind::Role => Box::pin(kinds_ext::watch_roles(client.clone(), ns)),
        ResourceKind::RoleBinding => Box::pin(kinds_ext::watch_rolebindings(client.clone(), ns)),
        ResourceKind::ClusterRole => Box::pin(kinds_ext::watch_clusterroles(client.clone())),
        ResourceKind::ClusterRoleBinding => {
            Box::pin(kinds_ext::watch_clusterrolebindings(client.clone()))
        }
        ResourceKind::HelmRelease | ResourceKind::Crd => return None,
    })
}

pub(crate) enum WatchDelta {
    Upsert(Box<ResourceRow>),
    Remove(String),
    Noop,
}

pub(crate) fn apply_delta(map: &mut BTreeMap<String, ResourceRow>, delta: WatchDelta) {
    match delta {
        WatchDelta::Upsert(row) if !row.name.is_empty() => {
            map.insert(row.name.clone(), *row);
        }
        WatchDelta::Remove(name) if !name.is_empty() => {
            map.remove(&name);
        }
        WatchDelta::Noop | WatchDelta::Upsert(_) | WatchDelta::Remove(_) => {}
    }
}

fn watch_pods(client: Client, namespace: String) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<Pod> = Api::namespaced(client, &namespace);
    let ns = namespace.clone();
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(pod)) | Ok(Event::InitApply(pod)) => {
                WatchDelta::Upsert(Box::new(pod_to_row(&pod, &ns)))
            }
            Ok(Event::Delete(pod)) => WatchDelta::Remove(pod.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_deployments(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<Deployment> = Api::namespaced(client, &namespace);
    let ns = namespace.clone();
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(dep)) | Ok(Event::InitApply(dep)) => {
                WatchDelta::Upsert(Box::new(deployment_to_row(&dep, &ns)))
            }
            Ok(Event::Delete(dep)) => WatchDelta::Remove(dep.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_statefulsets(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<StatefulSet> = Api::namespaced(client, &namespace);
    let ns = namespace.clone();
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(sts)) | Ok(Event::InitApply(sts)) => {
                WatchDelta::Upsert(Box::new(statefulset_to_row(&sts, &ns)))
            }
            Ok(Event::Delete(sts)) => WatchDelta::Remove(sts.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_jobs(client: Client, namespace: String) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<Job> = Api::namespaced(client, &namespace);
    let ns = namespace.clone();
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(job)) | Ok(Event::InitApply(job)) => {
                WatchDelta::Upsert(Box::new(job_to_row(&job, &ns)))
            }
            Ok(Event::Delete(job)) => WatchDelta::Remove(job.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_cronjobs(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<CronJob> = Api::namespaced(client, &namespace);
    let ns = namespace.clone();
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(cj)) | Ok(Event::InitApply(cj)) => {
                WatchDelta::Upsert(Box::new(cronjob_to_row(&cj, &ns)))
            }
            Ok(Event::Delete(cj)) => WatchDelta::Remove(cj.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_services(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<Service> = Api::namespaced(client, &namespace);
    let ns = namespace.clone();
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(svc)) | Ok(Event::InitApply(svc)) => {
                WatchDelta::Upsert(Box::new(service_to_row(&svc, &ns)))
            }
            Ok(Event::Delete(svc)) => WatchDelta::Remove(svc.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_ingresses(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<Ingress> = Api::namespaced(client, &namespace);
    let ns = namespace.clone();
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(ing)) | Ok(Event::InitApply(ing)) => {
                WatchDelta::Upsert(Box::new(ingress_to_row(&ing, &ns)))
            }
            Ok(Event::Delete(ing)) => WatchDelta::Remove(ing.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_configmaps(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<ConfigMap> = Api::namespaced(client, &namespace);
    let ns = namespace.clone();
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(cm)) | Ok(Event::InitApply(cm)) => {
                WatchDelta::Upsert(Box::new(configmap_to_row(&cm, &ns)))
            }
            Ok(Event::Delete(cm)) => WatchDelta::Remove(cm.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_secrets(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<Secret> = Api::namespaced(client, &namespace);
    let ns = namespace.clone();
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(secret)) | Ok(Event::InitApply(secret)) => {
                WatchDelta::Upsert(Box::new(secret_to_row(&secret, &ns)))
            }
            Ok(Event::Delete(secret)) => {
                WatchDelta::Remove(secret.metadata.name.unwrap_or_default())
            }
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_namespaces(client: Client) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<Namespace> = Api::all(client);
    watcher(api, WatchConfig::default())
        .map(|event| match event {
            Ok(Event::Apply(ns)) | Ok(Event::InitApply(ns)) => {
                WatchDelta::Upsert(Box::new(namespace_to_row(&ns)))
            }
            Ok(Event::Delete(ns)) => WatchDelta::Remove(ns.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn watch_nodes(client: Client) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<Node> = Api::all(client);
    watcher(api, WatchConfig::default())
        .map(|event| match event {
            Ok(Event::Apply(node)) | Ok(Event::InitApply(node)) => {
                WatchDelta::Upsert(Box::new(node_to_row(&node)))
            }
            Ok(Event::Delete(node)) => WatchDelta::Remove(node.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                note_watch_error(&err);
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

fn pod_to_row(pod: &Pod, namespace: &str) -> ResourceRow {
    let name = pod.metadata.name.clone().unwrap_or_default();
    let phase = pod
        .status
        .as_ref()
        .and_then(|s| s.phase.clone())
        .unwrap_or_else(|| "Unknown".into());
    let container_statuses = pod
        .status
        .as_ref()
        .and_then(|s| s.container_statuses.as_ref());

    let (ready_count, total, restarts) = match container_statuses {
        Some(statuses) => {
            let total = statuses.len() as i32;
            let ready = statuses.iter().filter(|c| c.ready).count() as i32;
            let restarts: i32 = statuses.iter().map(|c| c.restart_count).sum();
            (ready, total, restarts)
        }
        None => (0, 0, 0),
    };

    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        pod_ready_string(ready_count, total),
        phase,
        restarts.to_string(),
        format_age(pod.metadata.creation_timestamp.as_ref()),
    );
    row.controlled_by = pod_owner_kind(pod);
    row
}

fn pod_owner_kind(pod: &Pod) -> String {
    pod.metadata
        .owner_references
        .as_ref()
        .and_then(|refs| refs.first())
        .map(|owner| owner.kind.clone())
        .unwrap_or_else(|| "-".into())
}

fn deployment_to_row(dep: &Deployment, namespace: &str) -> ResourceRow {
    let name = dep.metadata.name.clone().unwrap_or_default();
    let status = dep.status.as_ref();
    let ready = status.and_then(|s| s.ready_replicas).unwrap_or(0);
    let desired = status
        .and_then(|s| s.replicas)
        .or_else(|| dep.spec.as_ref().and_then(|s| s.replicas))
        .unwrap_or(0);
    let updated = status.and_then(|s| s.updated_replicas).unwrap_or(0);
    let available = status.and_then(|s| s.available_replicas).unwrap_or(0);
    let phase = if ready == desired && desired > 0 {
        "Available"
    } else {
        "Progressing"
    };

    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        format!("{ready}/{desired}"),
        phase.to_string(),
        "-".to_string(),
        format_age(dep.metadata.creation_timestamp.as_ref()),
    );
    row.up_to_date = updated.to_string();
    row.active = available.to_string();
    row
}

fn statefulset_to_row(sts: &StatefulSet, namespace: &str) -> ResourceRow {
    let name = sts.metadata.name.clone().unwrap_or_default();
    let status = sts.status.as_ref();
    let ready = status.and_then(|s| s.ready_replicas).unwrap_or(0);
    let desired = status
        .map(|s| s.replicas)
        .or_else(|| sts.spec.as_ref().and_then(|s| s.replicas))
        .unwrap_or(0);

    ResourceRow::new(
        name,
        namespace.to_string(),
        format!("{ready}/{desired}"),
        if ready == desired && desired > 0 {
            "Ready".into()
        } else {
            "Progressing".into()
        },
        "-".to_string(),
        format_age(sts.metadata.creation_timestamp.as_ref()),
    )
}

fn job_to_row(job: &Job, namespace: &str) -> ResourceRow {
    let name = job.metadata.name.clone().unwrap_or_default();
    let status = job.status.as_ref();
    let succeeded = status.and_then(|s| s.succeeded).unwrap_or(0);
    let active = status.and_then(|s| s.active).unwrap_or(0);
    let failed = status.and_then(|s| s.failed).unwrap_or(0);
    let total = active + succeeded + failed;
    let phase = if succeeded > 0 && active == 0 {
        "Complete"
    } else if failed > 0 {
        "Failed"
    } else if active > 0 {
        "Running"
    } else {
        "Pending"
    };

    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        format!("{succeeded}/{total}"),
        phase.to_string(),
        "-".to_string(),
        format_age(job.metadata.creation_timestamp.as_ref()),
    );
    row.owner = job
        .metadata
        .owner_references
        .as_ref()
        .and_then(|refs| {
            refs.iter()
                .find(|r| r.kind == "CronJob")
                .map(|r| r.name.clone())
        })
        .unwrap_or_else(|| "-".into());
    row
}

fn cronjob_to_row(cj: &CronJob, namespace: &str) -> ResourceRow {
    let name = cj.metadata.name.clone().unwrap_or_default();
    let status = cj.status.as_ref();
    let suspend = cj.spec.as_ref().and_then(|s| s.suspend).unwrap_or(false);
    let schedule = cj
        .spec
        .as_ref()
        .map(|s| s.schedule.clone())
        .unwrap_or_else(|| "-".into());
    let timezone = cj
        .spec
        .as_ref()
        .and_then(|s| s.time_zone.clone())
        .unwrap_or_else(|| "UTC".into());
    let active = status
        .and_then(|s| s.active.as_ref())
        .map(|jobs| jobs.len().to_string())
        .unwrap_or_else(|| "0".into());
    let last_schedule = status
        .and_then(|s| s.last_schedule_time.as_ref())
        .map(|t| format_age(Some(t)))
        .unwrap_or_else(|| "-".into());
    let phase = if suspend {
        "Suspended".to_string()
    } else {
        "Active".to_string()
    };

    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        schedule.clone(),
        phase,
        "-".to_string(),
        format_age(cj.metadata.creation_timestamp.as_ref()),
    );
    row.schedule = schedule;
    row.timezone = timezone;
    row.resumed = if suspend {
        "False".into()
    } else {
        "True".into()
    };
    row.active = active;
    row.last_schedule = last_schedule;
    row
}

fn service_to_row(svc: &Service, namespace: &str) -> ResourceRow {
    let name = svc.metadata.name.clone().unwrap_or_default();
    let spec = svc.spec.as_ref();
    let svc_type = spec
        .and_then(|s| s.type_.clone())
        .unwrap_or_else(|| "ClusterIP".into());

    let cluster_ip = spec
        .and_then(|s| s.cluster_ip.clone())
        .filter(|ip| !ip.is_empty())
        .unwrap_or_else(|| "None".into());

    let external_ip = format_service_external_ips(svc);
    let (ports, service_ports) = format_service_ports(spec);

    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        "-".to_string(),
        "Active".to_string(),
        "-".to_string(),
        format_age(svc.metadata.creation_timestamp.as_ref()),
    );
    row.service_type = svc_type;
    row.cluster_ip = cluster_ip;
    row.external_ip = external_ip;
    row.ports = ports;
    row.service_ports = service_ports;
    row
}

fn format_service_ports(
    spec: Option<&k8s_openapi::api::core::v1::ServiceSpec>,
) -> (String, Vec<u16>) {
    let Some(ports) = spec.and_then(|s| s.ports.as_ref()) else {
        return ("-".into(), Vec::new());
    };
    if ports.is_empty() {
        return ("-".into(), Vec::new());
    }
    let mut numbers = Vec::new();
    let display = ports
        .iter()
        .map(|p| {
            numbers.push(p.port as u16);
            let proto = p.protocol.as_deref().unwrap_or("TCP");
            format!("{}/{}", p.port, proto)
        })
        .collect::<Vec<_>>()
        .join(", ");
    (display, numbers)
}

fn format_service_external_ips(svc: &Service) -> String {
    let mut ips = Vec::new();
    if let Some(spec) = &svc.spec {
        if let Some(ext) = &spec.external_ips {
            ips.extend(ext.iter().cloned());
        }
    }
    if ips.is_empty() {
        if let Some(lb) = svc.status.as_ref().and_then(|s| s.load_balancer.as_ref()) {
            if let Some(ingress) = &lb.ingress {
                for entry in ingress {
                    if let Some(ip) = &entry.ip {
                        ips.push(ip.clone());
                    } else if let Some(host) = &entry.hostname {
                        ips.push(host.clone());
                    }
                }
            }
        }
    }
    if ips.is_empty() {
        "-".into()
    } else {
        ips.join(", ")
    }
}

fn ingress_to_row(ing: &Ingress, namespace: &str) -> ResourceRow {
    let name = ing.metadata.name.clone().unwrap_or_default();
    let hosts = ing
        .spec
        .as_ref()
        .and_then(|s| s.rules.as_ref())
        .map(|rules| rules.len())
        .unwrap_or(0);

    ResourceRow::new(
        name,
        namespace.to_string(),
        "-".to_string(),
        format!("{hosts} rules"),
        "-".to_string(),
        format_age(ing.metadata.creation_timestamp.as_ref()),
    )
}

fn configmap_to_row(cm: &ConfigMap, namespace: &str) -> ResourceRow {
    let name = cm.metadata.name.clone().unwrap_or_default();
    let keys = cm.data.as_ref().map(|d| d.len()).unwrap_or(0);

    ResourceRow::new(
        name,
        namespace.to_string(),
        "-".to_string(),
        format!("{keys} keys"),
        "-".to_string(),
        format_age(cm.metadata.creation_timestamp.as_ref()),
    )
}

fn secret_to_row(secret: &Secret, namespace: &str) -> ResourceRow {
    let name = secret.metadata.name.clone().unwrap_or_default();
    let keys = secret
        .data
        .as_ref()
        .map(|d| d.len())
        .or_else(|| secret.string_data.as_ref().map(|d| d.len()))
        .unwrap_or(0);
    let secret_type = secret.type_.clone().unwrap_or_else(|| "Opaque".into());

    ResourceRow::new(
        name,
        namespace.to_string(),
        "-".to_string(),
        format!("{secret_type} ({keys} keys)"),
        "-".to_string(),
        format_age(secret.metadata.creation_timestamp.as_ref()),
    )
}

fn namespace_to_row(ns: &Namespace) -> ResourceRow {
    let name = ns.metadata.name.clone().unwrap_or_default();
    let phase = ns
        .status
        .as_ref()
        .and_then(|s| s.phase.clone())
        .unwrap_or_else(|| "Unknown".into());

    ResourceRow::new(
        name.clone(),
        name,
        "-".to_string(),
        phase,
        "-".to_string(),
        format_age(ns.metadata.creation_timestamp.as_ref()),
    )
}

fn node_to_row(node: &Node) -> ResourceRow {
    let name = node.metadata.name.clone().unwrap_or_default();
    let ready = node
        .status
        .as_ref()
        .and_then(|s| s.conditions.as_ref())
        .and_then(|conds| {
            conds
                .iter()
                .find(|c| c.type_ == "Ready")
                .map(|c| c.status.clone())
        })
        .unwrap_or_else(|| "Unknown".into());

    ResourceRow::new(
        name.clone(),
        "-".to_string(),
        ready,
        node.status
            .as_ref()
            .and_then(|s| s.node_info.as_ref())
            .map(|i| i.kubelet_version.clone())
            .unwrap_or_else(|| "-".into()),
        "-".to_string(),
        format_age(node.metadata.creation_timestamp.as_ref()),
    )
}

/// Initial list fetch used to seed stores or on-demand kinds.
pub async fn list_initial_rows(
    client: &Client,
    namespace: &str,
    kind: ResourceKind,
) -> Result<Vec<ResourceRow>> {
    match kind {
        ResourceKind::Pod => {
            let api: Api<Pod> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|p| pod_to_row(p, namespace))
                .collect())
        }
        ResourceKind::Deployment => {
            let api: Api<Deployment> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|d| deployment_to_row(d, namespace))
                .collect())
        }
        ResourceKind::StatefulSet => {
            let api: Api<StatefulSet> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|s| statefulset_to_row(s, namespace))
                .collect())
        }
        ResourceKind::DaemonSet => {
            let api: Api<DaemonSet> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|d| kinds_ext::daemonset_to_row(d, namespace))
                .collect())
        }
        ResourceKind::ReplicaSet => {
            let api: Api<ReplicaSet> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|r| kinds_ext::replicaset_to_row(r, namespace))
                .collect())
        }
        ResourceKind::Job => {
            let api: Api<Job> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|j| job_to_row(j, namespace))
                .collect())
        }
        ResourceKind::CronJob => {
            let api: Api<CronJob> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|c| cronjob_to_row(c, namespace))
                .collect())
        }
        ResourceKind::HorizontalPodAutoscaler => {
            let api: Api<HorizontalPodAutoscaler> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|h| kinds_ext::hpa_to_row(h, namespace))
                .collect())
        }
        ResourceKind::Service => {
            let api: Api<Service> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|s| service_to_row(s, namespace))
                .collect())
        }
        ResourceKind::Ingress => {
            let api: Api<Ingress> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|i| ingress_to_row(i, namespace))
                .collect())
        }
        ResourceKind::ConfigMap => {
            let api: Api<ConfigMap> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|c| configmap_to_row(c, namespace))
                .collect())
        }
        ResourceKind::Secret => {
            let api: Api<Secret> = Api::namespaced(client.clone(), namespace);
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(|s| secret_to_row(s, namespace))
                .collect())
        }
        ResourceKind::Namespace => {
            let api: Api<Namespace> = Api::all(client.clone());
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(namespace_to_row)
                .collect())
        }
        ResourceKind::Node => {
            let api: Api<Node> = Api::all(client.clone());
            Ok(api
                .list(&ListParams::default())
                .await?
                .items
                .iter()
                .map(node_to_row)
                .collect())
        }
        ResourceKind::NetworkPolicy => kinds_ext::list_networkpolicies(client, namespace).await,
        ResourceKind::PersistentVolumeClaim => kinds_ext::list_pvcs(client, namespace).await,
        ResourceKind::StorageClass => kinds_ext::list_storageclasses(client).await,
        ResourceKind::Role => kinds_ext::list_roles(client, namespace).await,
        ResourceKind::RoleBinding => kinds_ext::list_rolebindings(client, namespace).await,
        ResourceKind::ClusterRole => kinds_ext::list_clusterroles(client).await,
        ResourceKind::ClusterRoleBinding => kinds_ext::list_clusterrolebindings(client).await,
        ResourceKind::HelmRelease => helm::list_helm_releases(client, namespace).await,
        ResourceKind::Crd => Ok(Vec::new()),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn api_error_with(code: u16, reason: &str) -> kube::Error {
        let resp = kube::core::ErrorResponse {
            status: "Failure".into(),
            message: "denied".into(),
            reason: reason.into(),
            code,
        };
        kube::Error::Api(resp)
    }

    fn api_error(code: u16) -> kube::Error {
        api_error_with(code, "Unauthorized")
    }

    #[test]
    fn rbac_forbidden_is_not_an_auth_failure() {
        use kube::runtime::watcher::Error as W;
        assert!(watcher_auth_error(&W::InitialListFailed(api_error(401))));
        assert!(watcher_auth_error(&W::WatchStartFailed(api_error_with(
            403,
            "Unauthorized"
        ))));
        assert!(!watcher_auth_error(&W::WatchStartFailed(api_error(500))));
        assert!(!watcher_auth_error(&W::WatchStartFailed(api_error_with(
            403,
            "Forbidden"
        ))));
        match api_error_with(403, "Forbidden") {
            kube::Error::Api(resp) => assert!(!watcher_auth_error(&W::WatchError(resp))),
            other => panic!("expected Api error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn auth_error_signal_wakes_watch() {
        let signal = AuthSignal::default();
        let err = kube::runtime::watcher::Error::InitialListFailed(api_error(401));
        AUTH_SIGNAL
            .scope(signal.clone(), async {
                note_watch_error(&err);
                tokio::time::timeout(std::time::Duration::from_secs(1), signal.notify.notified())
                    .await
                    .expect("auth error must wake the watch task");
            })
            .await;
    }

    /// End-to-end: the watch task gets 401 with the cached credential, re-runs
    /// the kubeconfig exec plugin (token file flips to "new"), swaps the shared
    /// client and repopulates rows — without a manual refresh.
    #[tokio::test]
    async fn unauthorized_watch_auto_renews_credentials() {
        use crate::resources::ResourceKind;
        let _env = crate::config::ENV_LOCK.lock().await;
        let dir = std::env::temp_dir().join(format!(
            "rusticlens-auto-renew-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let token_file = dir.join("token");
        std::fs::write(&token_file, "old").unwrap();
        let plugin = dir.join("plugin.sh");
        std::fs::write(
            &plugin,
            format!(
                "#!/bin/sh\nexp=$(date -u -d '+1 hour' +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -v+1H +%Y-%m-%dT%H:%M:%SZ)\nprintf '{{\"apiVersion\":\"client.authentication.k8s.io/v1\",\"kind\":\"ExecCredential\",\"status\":{{\"token\":\"%s\",\"expirationTimestamp\":\"%s\"}}}}' \"$(cat {})\" \"$exp\"\n",
                token_file.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen_srv = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let auth = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                    .and_then(|l| l.split_whitespace().last())
                    .unwrap_or("")
                    .to_string();
                seen_srv.lock().unwrap().push(auth.clone());
                let (status, body) = if auth == "new" {
                    let watch = req.starts_with("GET /api/v1/namespaces/default/configmaps")
                        && req.contains("watch=true");
                    if watch {
                        (
                            "200 OK",
                            String::from(
                                r#"{"type":"ADDED","object":{"apiVersion":"v1","kind":"ConfigMap","metadata":{"name":"renewed","namespace":"default","resourceVersion":"2"},"data":{"a":"b"}}}"#,
                            ),
                        )
                    } else {
                        (
                            "200 OK",
                            String::from(
                                r#"{"apiVersion":"v1","kind":"ConfigMapList","metadata":{"resourceVersion":"1"},"items":[{"metadata":{"name":"renewed","namespace":"default","resourceVersion":"2"},"data":{"a":"b"}}]}"#,
                            ),
                        )
                    }
                } else {
                    (
                        "401 Unauthorized",
                        String::from(
                            r#"{"kind":"Status","apiVersion":"v1","metadata":{},"status":"Failure","message":"expired","reason":"Unauthorized","code":401}"#,
                        ),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let kubeconfig = dir.join("config");
        std::fs::write(
            &kubeconfig,
            format!(
                "apiVersion: v1\nkind: Config\ncurrent-context: tst\nclusters:\n- name: c\n  cluster:\n    server: http://{addr}\ncontexts:\n- name: tst\n  context:\n    cluster: c\n    user: u\nusers:\n- name: u\n  user:\n    exec:\n      apiVersion: client.authentication.k8s.io/v1\n      command: {}\n",
                plugin.display()
            ),
        )
        .unwrap();
        let prev = std::env::var_os("KUBECONFIG");
        std::env::set_var("KUBECONFIG", &kubeconfig);
        let config = crate::config::config_for_context("tst").await.unwrap();
        let client = Client::try_from(config).unwrap();
        let shared = shared_client(client);

        let mut controller = WatchController::new();
        controller
            .start_kind(
                shared.clone(),
                "tst".into(),
                "default".into(),
                ResourceKind::ConfigMap,
            )
            .await
            .unwrap();

        // Let the old credential fail with 401, then simulate `tsh login`
        // refreshing the credential plugin's token file.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        std::fs::write(&token_file, "new").unwrap();

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        let mut rows = Vec::new();
        while tokio::time::Instant::now() < deadline {
            rows = controller.snapshot(ResourceKind::ConfigMap).rows;
            if rows.iter().any(|r| r.name == "renewed") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        controller.stop_all().await;
        match prev {
            Some(v) => std::env::set_var("KUBECONFIG", v),
            None => std::env::remove_var("KUBECONFIG"),
        }
        let _ = std::fs::remove_dir_all(&dir);
        let tokens = seen.lock().unwrap().clone();
        assert!(
            tokens.iter().any(|t| t == "old"),
            "old token never tried: {tokens:?}"
        );
        assert!(
            rows.iter().any(|r| r.name == "renewed"),
            "watch did not recover after credential change; tokens seen: {tokens:?}"
        );
    }
}
