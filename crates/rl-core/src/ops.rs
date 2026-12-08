use futures::{AsyncBufReadExt, StreamExt};
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, ReplicaSet, StatefulSet};
use k8s_openapi::api::autoscaling::v1::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{
    ConfigMap, Namespace, Node, PersistentVolumeClaim, Pod, Secret, Service,
};
use k8s_openapi::api::networking::v1::{Ingress, NetworkPolicy};
use k8s_openapi::api::rbac::v1::{ClusterRole, ClusterRoleBinding, Role, RoleBinding};
use k8s_openapi::api::storage::v1::StorageClass;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference;
use kube::api::{
    Api, DeleteParams, DynamicObject, ListParams, LogParams, Patch, PatchParams, PostParams,
};
use kube::discovery::{Discovery, Scope};
use kube::Client;
use kube_core::gvk::GroupVersionKind;
use serde::Deserialize;
use tokio::sync::mpsc::Sender;

use crate::containers;
use crate::crd;
use crate::error::Result;
use crate::plugins::get_dynamic_yaml;
use crate::resources::{CrdTarget, ResourceKind};

pub async fn list_namespaces(client: &Client) -> Result<Vec<String>> {
    let api: Api<Namespace> = Api::all(client.clone());
    let list = api.list(&ListParams::default()).await?;
    let mut names: Vec<String> = list
        .items
        .into_iter()
        .filter_map(|ns| ns.metadata.name)
        .collect();
    names.sort();
    Ok(names)
}

pub async fn get_resource_yaml(
    client: &Client,
    namespace: &str,
    kind: ResourceKind,
    name: &str,
    crd_target: Option<&CrdTarget>,
    reveal_secrets: bool,
) -> Result<String> {
    let yaml = match kind {
        ResourceKind::Pod => {
            let api: Api<Pod> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::Deployment => {
            let api: Api<Deployment> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::StatefulSet => {
            let api: Api<StatefulSet> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::DaemonSet => {
            let api: Api<DaemonSet> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::ReplicaSet => {
            let api: Api<ReplicaSet> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::HorizontalPodAutoscaler => {
            let api: Api<HorizontalPodAutoscaler> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::Job => {
            let api: Api<Job> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::CronJob => {
            let api: Api<CronJob> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::Service => {
            let api: Api<Service> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::Ingress => {
            let api: Api<Ingress> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::NetworkPolicy => {
            let api: Api<NetworkPolicy> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::PersistentVolumeClaim => {
            let api: Api<PersistentVolumeClaim> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::StorageClass => {
            let api: Api<StorageClass> = Api::all(client.clone());
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::Role => {
            let api: Api<Role> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::RoleBinding => {
            let api: Api<RoleBinding> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::ClusterRole => {
            let api: Api<ClusterRole> = Api::all(client.clone());
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::ClusterRoleBinding => {
            let api: Api<ClusterRoleBinding> = Api::all(client.clone());
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::ConfigMap => {
            let api: Api<ConfigMap> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::Secret => {
            let api: Api<Secret> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::Namespace => {
            let api: Api<Namespace> = Api::all(client.clone());
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::Node => {
            let api: Api<Node> = Api::all(client.clone());
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::HelmRelease => {
            let api: Api<Secret> = Api::namespaced(client.clone(), namespace);
            serde_yaml::to_string(&api.get(name).await?)?
        }
        ResourceKind::Crd => {
            let target = crd_target
                .ok_or_else(|| crate::error::Error::Message("no CRD type selected".into()))?;
            get_dynamic_yaml(client, namespace, &target.group, &target.display_name, name).await?
        }
    };
    if kind == ResourceKind::Secret && !reveal_secrets {
        Ok(mask_secret_yaml(yaml))
    } else {
        Ok(yaml)
    }
}

/// Redact Secret payload values for the describe view; the edit path passes
/// `reveal_secrets = true` so a save does not overwrite data with placeholders.
fn mask_secret_yaml(yaml: String) -> String {
    let Ok(mut value) = serde_yaml::from_str::<serde_yaml::Value>(&yaml) else {
        return yaml;
    };
    for key in ["data", "stringData"] {
        if let Some(map) = value.get_mut(key).and_then(|v| v.as_mapping_mut()) {
            for (_k, v) in map.iter_mut() {
                *v = serde_yaml::Value::String("<redacted>".into());
            }
        }
    }
    serde_yaml::to_string(&value).unwrap_or(yaml)
}

pub async fn delete_resource(
    client: &Client,
    namespace: &str,
    kind: ResourceKind,
    name: &str,
    crd_target: Option<&CrdTarget>,
    force: bool,
) -> Result<()> {
    let params = if force {
        DeleteParams {
            grace_period_seconds: Some(0),
            ..Default::default()
        }
    } else {
        DeleteParams::default()
    };
    match kind {
        ResourceKind::Pod => {
            Api::<Pod>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::Deployment => {
            Api::<Deployment>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::StatefulSet => {
            Api::<StatefulSet>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::DaemonSet => {
            Api::<DaemonSet>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::ReplicaSet => {
            Api::<ReplicaSet>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::HorizontalPodAutoscaler => {
            Api::<HorizontalPodAutoscaler>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::Job => {
            Api::<Job>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::CronJob => {
            Api::<CronJob>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::Service => {
            Api::<Service>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::Ingress => {
            Api::<Ingress>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::NetworkPolicy => {
            Api::<NetworkPolicy>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::PersistentVolumeClaim => {
            Api::<PersistentVolumeClaim>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::StorageClass => {
            Api::<StorageClass>::all(client.clone())
                .delete(name, &params)
                .await?;
        }
        ResourceKind::Role => {
            Api::<Role>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::RoleBinding => {
            Api::<RoleBinding>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::ClusterRole => {
            Api::<ClusterRole>::all(client.clone())
                .delete(name, &params)
                .await?;
        }
        ResourceKind::ClusterRoleBinding => {
            Api::<ClusterRoleBinding>::all(client.clone())
                .delete(name, &params)
                .await?;
        }
        ResourceKind::ConfigMap => {
            Api::<ConfigMap>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::Secret | ResourceKind::HelmRelease => {
            Api::<Secret>::namespaced(client.clone(), namespace)
                .delete(name, &params)
                .await?;
        }
        ResourceKind::Namespace => {
            Api::<Namespace>::all(client.clone())
                .delete(name, &params)
                .await?;
        }
        ResourceKind::Node => {
            Api::<Node>::all(client.clone())
                .delete(name, &params)
                .await?;
        }
        ResourceKind::Crd => {
            let target = crd_target
                .ok_or_else(|| crate::error::Error::Message("no CRD type selected".into()))?;
            delete_dynamic(client, namespace, target, name).await?;
        }
    }
    Ok(())
}

async fn delete_dynamic(
    client: &Client,
    namespace: &str,
    target: &CrdTarget,
    name: &str,
) -> Result<()> {
    use kube::api::Api;
    use kube::discovery::{Discovery, Scope};

    let discovery = Discovery::new(client.clone()).run().await?;
    let (ar, caps) = discovery
        .get(&target.group)
        .and_then(|group| group.recommended_kind(&target.display_name))
        .ok_or_else(|| crate::error::Error::Message("CRD not in discovery".into()))?;

    let api: Api<kube::api::DynamicObject> = if caps.scope == Scope::Cluster {
        Api::all_with(client.clone(), &ar)
    } else {
        Api::namespaced_with(client.clone(), namespace, &ar)
    };
    api.delete(name, &DeleteParams::default()).await?;
    Ok(())
}

const MAX_LOG_LINES: usize = 500;
pub const LOG_CHUNK_LINES: i64 = 500;
/// Initial tail when opening a log tab (Freelens uses 500).
pub const LOG_INITIAL_TAIL_LINES: i64 = 500;
/// Poll interval for incremental log fetches via `sinceTime`.
pub const LOG_POLL_INTERVAL_SECS: u64 = 10;

/// Poll interval override: `RUSTICLENS_LOG_POLL_SECS` (default 10s).
pub fn log_poll_interval_secs() -> u64 {
    std::env::var("RUSTICLENS_LOG_POLL_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(LOG_POLL_INTERVAL_SECS)
}
/// Must match `rl-app` log tab line cap (used to bound older-log API requests).
pub const LOG_BUFFER_MAX_LINES: usize = 2_000;
/// Hard caps for a single log API fetch, so a chatty pod cannot spike memory.
const MAX_FETCH_LINES: usize = 5_000;
const MAX_FETCH_BYTES: usize = 2_000_000;

pub async fn fetch_pod_logs_tail(
    client: &Client,
    namespace: &str,
    pod_name: &str,
    container: Option<&str>,
    timestamps: bool,
    tail_lines: i64,
) -> Result<Vec<String>> {
    let api: Api<Pod> = Api::namespaced(client.clone(), namespace);
    // Skip the extra API round-trip when the caller already resolved a container.
    let container = match container {
        Some(container) => container.to_string(),
        None => containers::resolve_container(client, namespace, pod_name, None).await?,
    };

    let params = LogParams {
        container: Some(container),
        follow: false,
        tail_lines: Some(tail_lines),
        limit_bytes: Some(MAX_FETCH_BYTES as i64),
        timestamps,
        ..Default::default()
    };

    read_log_lines(api, pod_name, &params).await
}

/// Fetch log lines newer than `since_time` (Kubernetes `sinceTime` query param).
pub async fn fetch_pod_logs_since(
    client: &Client,
    namespace: &str,
    pod_name: &str,
    container: Option<&str>,
    since_time: chrono::DateTime<chrono::Utc>,
) -> Result<Vec<String>> {
    let api: Api<Pod> = Api::namespaced(client.clone(), namespace);
    let container = match container {
        Some(container) => container.to_string(),
        None => containers::resolve_container(client, namespace, pod_name, None).await?,
    };

    let params = LogParams {
        container: Some(container),
        follow: false,
        since_time: Some(since_time),
        limit_bytes: Some(MAX_FETCH_BYTES as i64),
        timestamps: true,
        ..Default::default()
    };

    read_log_lines(api, pod_name, &params).await
}

/// Parse an RFC3339 `sinceTime` value stored between polls.
pub fn parse_log_since_time(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&chrono::Utc))
}

/// When no log lines exist yet, poll from "now".
pub fn fallback_log_since_time() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}

/// RFC3339 timestamp prefix on Kubernetes log lines (when `timestamps=true`).
pub fn parse_log_line_timestamp(line: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let prefix = line.split_whitespace().next()?;
    chrono::DateTime::parse_from_rfc3339(prefix)
        .ok()
        .map(|dt| dt.with_timezone(&chrono::Utc))
}

/// `sinceTime` for the next poll: last timestamped line + 1 ns.
///
/// The old cursor added a full second, which silently skipped every line that
/// arrived in the same second as the previous poll. Scanning backwards also
/// ignores non-timestamped lines (e.g. a truncation marker).
pub fn since_time_after_lines(lines: &[String]) -> Option<chrono::DateTime<chrono::Utc>> {
    lines
        .iter()
        .rev()
        .find_map(|line| parse_log_line_timestamp(line))
        .map(|stamp| stamp + chrono::Duration::nanoseconds(1))
}

/// Strip the leading RFC3339 timestamp for display when the user hides timestamps.
pub fn strip_log_timestamp(line: &str) -> &str {
    match line.find(' ') {
        Some(idx) if parse_log_line_timestamp(line).is_some() => &line[idx + 1..],
        _ => line,
    }
}

/// Remove ANSI SGR/CSI escape sequences (colors, bold, etc.) from terminal output.
///
/// Operates on bytes and copies non-escape bytes verbatim, so UTF-8 (Indonesian
/// text, emoji) survives instead of being turned into mojibake.
pub fn strip_ansi_codes(input: &str) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\x1b' && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            i += 2;
            while i < bytes.len() {
                let b = bytes[i];
                i += 1;
                if b.is_ascii_alphabetic() || b == b'@' {
                    break;
                }
            }
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod ansi_tests {
    use super::strip_ansi_codes;

    #[test]
    fn strips_sgr_codes() {
        let raw = "\x1b[1;4mhttp://example.com\x1b[0m";
        assert_eq!(strip_ansi_codes(raw), "http://example.com");
    }

    #[test]
    fn preserves_utf8_while_stripping() {
        let raw = "\x1b[32mTransaksi — païd ✅\x1b[0m";
        assert_eq!(strip_ansi_codes(raw), "Transaksi — païd ✅");
    }
}

async fn read_log_lines(api: Api<Pod>, pod_name: &str, params: &LogParams) -> Result<Vec<String>> {
    let stream = api.log_stream(pod_name, params).await?;
    let mut lines = stream.lines();
    let mut out = Vec::new();
    let mut bytes = 0usize;

    while let Some(line) = lines
        .next()
        .await
        .transpose()
        .map_err(|err| crate::error::Error::Message(err.to_string()))?
    {
        if !line.is_empty() {
            bytes += line.len() + 1;
            out.push(line);
            // Stop before a burst can balloon memory; the next poll resumes from
            // the last real timestamp because the marker is skipped by the cursor.
            if out.len() >= MAX_FETCH_LINES || bytes >= MAX_FETCH_BYTES {
                out.push("… (log output truncated; poll again to continue)".to_string());
                break;
            }
        }
    }

    Ok(out)
}

pub async fn stream_pod_logs(
    client: &Client,
    namespace: &str,
    pod_name: &str,
    container: Option<&str>,
    timestamps: bool,
    tx: Sender<String>,
) -> Result<()> {
    let api: Api<Pod> = Api::namespaced(client.clone(), namespace);
    let container = containers::resolve_container(client, namespace, pod_name, container).await?;

    let params = LogParams {
        container: Some(container),
        follow: true,
        tail_lines: Some(MAX_LOG_LINES as i64),
        timestamps,
        ..Default::default()
    };

    let stream = api.log_stream(pod_name, &params).await?;
    let mut lines = stream.lines();

    while let Some(line) = lines
        .next()
        .await
        .transpose()
        .map_err(|err| crate::error::Error::Message(err.to_string()))?
    {
        if tx.send(line).await.is_err() {
            break;
        }
    }

    Ok(())
}

/// Pods matched by a Service's selector, plus the selector itself.
#[derive(Debug, Clone, Default)]
pub struct ServicePods {
    pub names: Vec<String>,
    /// `k=v,k2=v2` label selector from the Service spec; `None` when missing/empty.
    pub selector: Option<String>,
}

/// Pods selected by a Service's `spec.selector` labels (empty if headless / no selector).
pub async fn list_pods_for_service(
    client: &Client,
    namespace: &str,
    service_name: &str,
) -> Result<ServicePods> {
    let api: Api<Service> = Api::namespaced(client.clone(), namespace);
    let svc = api.get(service_name).await?;
    let Some(selector) = svc.spec.as_ref().and_then(|s| s.selector.as_ref()) else {
        return Ok(ServicePods::default());
    };
    if selector.is_empty() {
        return Ok(ServicePods::default());
    }
    let label_sel = selector
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(",");
    let pods: Api<Pod> = Api::namespaced(client.clone(), namespace);
    let list = pods.list(&ListParams::default().labels(&label_sel)).await?;
    let mut names: Vec<String> = list
        .items
        .into_iter()
        .filter_map(|p| p.metadata.name)
        .collect();
    names.sort();
    Ok(ServicePods {
        names,
        selector: Some(label_sel),
    })
}

/// Poll logs from multiple pods (initial tail + periodic `sinceTime` fetches).
/// Prefer this over follow streams when many pods would open too many connections.
pub async fn poll_multi_pod_logs(
    client: &Client,
    namespace: &str,
    pod_names: Vec<String>,
    _timestamps: bool,
    tx: Sender<String>,
) -> Result<()> {
    if pod_names.is_empty() {
        let _ = tx
            .send("No pods to stream (empty selector or no endpoints).".into())
            .await;
        return Ok(());
    }

    const MULTI_TAIL: i64 = 80;
    let poll_secs = log_poll_interval_secs();
    let interval = std::time::Duration::from_secs(poll_secs);
    let total = pod_names.len();

    if tx
        .send(format!(
            "Fetching recent logs from {total} pod(s)… (poll every {poll_secs}s)"
        ))
        .await
        .is_err()
    {
        return Ok(());
    }

    // Always request API timestamps so sinceTime cursors work (same as GUI log tabs).
    let mut since_by_pod: std::collections::HashMap<String, chrono::DateTime<chrono::Utc>> =
        std::collections::HashMap::new();

    // Fetch every pod's initial tail concurrently: serial fetches make a 10s
    // poll cycle impossible to finish with more than a handful of pods.
    let tails = futures::future::join_all(pod_names.iter().map(|pod_name| {
        let client = client.clone();
        let namespace = namespace.to_string();
        let pod_name = pod_name.clone();
        async move {
            let result =
                fetch_pod_logs_tail(&client, &namespace, &pod_name, None, true, MULTI_TAIL).await;
            (pod_name, result)
        }
    }))
    .await;

    for (i, (pod_name, result)) in tails.into_iter().enumerate() {
        let prefix = format!("[{pod_name}] ");
        match result {
            Ok(lines) if lines.is_empty() => {
                since_by_pod.insert(pod_name, fallback_log_since_time());
                if tx
                    .send(format!("{prefix}(no recent log lines) [{}/{total}]", i + 1))
                    .await
                    .is_err()
                {
                    return Ok(());
                }
            }
            Ok(lines) => {
                let next_since =
                    since_time_after_lines(&lines).unwrap_or_else(fallback_log_since_time);
                since_by_pod.insert(pod_name, next_since);
                for line in lines {
                    if tx.send(format!("{prefix}{line}")).await.is_err() {
                        return Ok(());
                    }
                }
            }
            Err(err) => {
                since_by_pod.insert(pod_name, fallback_log_since_time());
                if tx
                    .send(format!(
                        "{prefix}failed to fetch tail: {} [{}/{total}]",
                        err.user_message(),
                        i + 1
                    ))
                    .await
                    .is_err()
                {
                    return Ok(());
                }
            }
        }
    }

    if tx
        .send(format!(
            "--- polling {total} pod(s) every {poll_secs}s (Esc to close) ---"
        ))
        .await
        .is_err()
    {
        return Ok(());
    }

    loop {
        tokio::time::sleep(interval).await;

        let results = futures::future::join_all(pod_names.iter().map(|pod_name| {
            let client = client.clone();
            let namespace = namespace.to_string();
            let pod_name = pod_name.clone();
            let since = since_by_pod
                .get(&pod_name)
                .copied()
                .unwrap_or_else(fallback_log_since_time);
            async move {
                let result =
                    fetch_pod_logs_since(&client, &namespace, &pod_name, None, since).await;
                (pod_name, since, result)
            }
        }))
        .await;

        for (pod_name, since, result) in results {
            let prefix = format!("[{pod_name}] ");
            match result {
                Ok(new_lines) if new_lines.is_empty() => {}
                Ok(new_lines) => {
                    if let Some(next) = since_time_after_lines(&new_lines) {
                        since_by_pod.insert(pod_name.clone(), next);
                    }
                    for line in new_lines {
                        if tx.send(format!("{prefix}{line}")).await.is_err() {
                            return Ok(());
                        }
                    }
                }
                Err(err) => {
                    // Keep the previous cursor so a transient error cannot skip logs.
                    since_by_pod.entry(pod_name).or_insert(since);
                    if tx
                        .send(format!("{prefix}poll error: {}", err.user_message()))
                        .await
                        .is_err()
                    {
                        return Ok(());
                    }
                }
            }
        }
    }
}

/// Deprecated name kept for call sites — multi-pod logs use polling, not follow.
pub async fn stream_multi_pod_logs(
    client: &Client,
    namespace: &str,
    pod_names: Vec<String>,
    timestamps: bool,
    tx: Sender<String>,
) -> Result<()> {
    poll_multi_pod_logs(client, namespace, pod_names, timestamps, tx).await
}

/// Freelens/Lens-style interactive shell: prefer bash, then ash (Alpine), then sh.
pub const POD_SHELL_WRAPPER: &str = "clear; (bash || ash || sh)";

/// Quote one argument for a POSIX shell (for copyable `kubectl …` strings).
fn shell_quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

pub fn kubectl_exec_command(namespace: &str, pod_name: &str, container: Option<&str>) -> String {
    let ns = shell_quote(namespace);
    let pod = shell_quote(pod_name);
    match container {
        Some(c) => format!(
            "kubectl exec -it -n {ns} {pod} -c {} -- sh -c '{POD_SHELL_WRAPPER}'",
            shell_quote(c)
        ),
        None => format!("kubectl exec -it -n {ns} {pod} -- sh -c '{POD_SHELL_WRAPPER}'"),
    }
}

pub fn kubectl_attach_command(namespace: &str, pod_name: &str, container: Option<&str>) -> String {
    let ns = shell_quote(namespace);
    let pod = shell_quote(pod_name);
    match container {
        Some(c) => format!("kubectl attach -it -n {ns} {pod} -c {}", shell_quote(c)),
        None => format!("kubectl attach -it -n {ns} {pod}"),
    }
}

pub fn kubectl_edit_command(namespace: &str, resource_kind: &str, name: &str) -> String {
    format!(
        "kubectl edit -n {} {} {}",
        shell_quote(namespace),
        resource_kind.to_lowercase(),
        shell_quote(name)
    )
}

pub fn kubectl_rollout_restart_command(namespace: &str, name: &str) -> String {
    format!(
        "kubectl rollout restart deployment/{} -n {}",
        shell_quote(name),
        shell_quote(namespace)
    )
}

/// Default Job name for a manual CronJob trigger (`<cronjob>-manual-<UTC stamp>`).
pub fn manual_job_name(name: &str) -> String {
    let suffix = chrono::Utc::now().format("%Y%m%d%H%M%S").to_string();
    // Kubernetes object names are limited to 63 characters. A long CronJob
    // name plus "-manual-<14-digit stamp>" would exceed that and be rejected.
    let tail = format!("-manual-{suffix}");
    let max_base = 63usize.saturating_sub(tail.len());
    let base: String = name.chars().take(max_base).collect();
    let base = base.trim_end_matches('-');
    format!("{base}{tail}")
}

pub async fn trigger_cronjob(
    client: &Client,
    namespace: &str,
    name: &str,
    job_name: Option<&str>,
) -> Result<()> {
    let api: Api<CronJob> = Api::namespaced(client.clone(), namespace);
    let cj = api.get(name).await?;
    let template = cj
        .spec
        .as_ref()
        .map(|s| s.job_template.clone())
        .ok_or_else(|| crate::error::Error::Message("cronjob has no job template".into()))?;

    let job_name = match job_name {
        Some(job_name) if !job_name.trim().is_empty() => job_name.trim().to_string(),
        _ => manual_job_name(name),
    };
    let owner_refs = cj.metadata.uid.as_ref().map(|uid| {
        vec![OwnerReference {
            api_version: "batch/v1".into(),
            kind: "CronJob".into(),
            name: name.to_string(),
            uid: uid.clone(),
            controller: Some(true),
            block_owner_deletion: Some(true),
        }]
    });

    let job = Job {
        metadata: kube::api::ObjectMeta {
            name: Some(job_name),
            namespace: Some(namespace.to_string()),
            owner_references: owner_refs,
            ..Default::default()
        },
        spec: template.spec,
        ..Default::default()
    };

    Api::<Job>::namespaced(client.clone(), namespace)
        .create(&PostParams::default(), &job)
        .await?;
    Ok(())
}

pub async fn set_cronjob_suspended(
    client: &Client,
    namespace: &str,
    name: &str,
    suspend: bool,
) -> Result<()> {
    let api: Api<CronJob> = Api::namespaced(client.clone(), namespace);
    let patch = serde_json::json!({ "spec": { "suspend": suspend } });
    api.patch(name, &PatchParams::default(), &Patch::Merge(&patch))
        .await?;
    Ok(())
}

pub async fn restart_deployment(client: &Client, namespace: &str, name: &str) -> Result<()> {
    let api: Api<Deployment> = Api::namespaced(client.clone(), namespace);
    rollout_restart_patch(&api, name).await
}

pub async fn restart_statefulset(client: &Client, namespace: &str, name: &str) -> Result<()> {
    let api: Api<StatefulSet> = Api::namespaced(client.clone(), namespace);
    rollout_restart_patch(&api, name).await
}

pub async fn restart_daemonset(client: &Client, namespace: &str, name: &str) -> Result<()> {
    let api: Api<DaemonSet> = Api::namespaced(client.clone(), namespace);
    rollout_restart_patch(&api, name).await
}

async fn rollout_restart_patch<K>(api: &Api<K>, name: &str) -> Result<()>
where
    K: kube::Resource<DynamicType = ()>
        + Clone
        + std::fmt::Debug
        + serde::Serialize
        + serde::de::DeserializeOwned,
{
    let now = chrono::Utc::now().to_rfc3339();
    let patch = serde_json::json!({
        "spec": {
            "template": {
                "metadata": {
                    "annotations": {
                        "kubectl.kubernetes.io/restartedAt": now
                    }
                }
            }
        }
    });
    api.patch(name, &PatchParams::default(), &Patch::Strategic(&patch))
        .await?;
    Ok(())
}

pub async fn scale_deployment(
    client: &Client,
    namespace: &str,
    name: &str,
    replicas: i32,
) -> Result<()> {
    let api: Api<Deployment> = Api::namespaced(client.clone(), namespace);
    scale_replicas_patch(&api, name, replicas).await
}

pub async fn scale_statefulset(
    client: &Client,
    namespace: &str,
    name: &str,
    replicas: i32,
) -> Result<()> {
    let api: Api<StatefulSet> = Api::namespaced(client.clone(), namespace);
    scale_replicas_patch(&api, name, replicas).await
}

pub async fn scale_replicaset(
    client: &Client,
    namespace: &str,
    name: &str,
    replicas: i32,
) -> Result<()> {
    let api: Api<ReplicaSet> = Api::namespaced(client.clone(), namespace);
    scale_replicas_patch(&api, name, replicas).await
}

async fn scale_replicas_patch<K>(api: &Api<K>, name: &str, replicas: i32) -> Result<()>
where
    K: kube::Resource<DynamicType = ()>
        + Clone
        + std::fmt::Debug
        + serde::Serialize
        + serde::de::DeserializeOwned,
{
    let patch = serde_json::json!({ "spec": { "replicas": replicas } });
    api.patch(name, &PatchParams::default(), &Patch::Merge(&patch))
        .await?;
    Ok(())
}

/// Apply one or more YAML documents via server-side apply.
pub async fn apply_yaml(
    client: &Client,
    default_namespace: &str,
    yaml: &str,
    discovery: &Discovery,
    force: bool,
) -> Result<Vec<String>> {
    // First pass: parse + resolve every document. A malformed later document
    // must not leave earlier documents applied.
    let mut prepared: Vec<(Api<DynamicObject>, String, String, serde_json::Value)> = Vec::new();

    for doc in serde_yaml::Deserializer::from_str(yaml) {
        let yaml_value: serde_yaml::Value = Deserialize::deserialize(doc)?;
        let json: serde_json::Value = serde_json::to_value(yaml_value)?;
        let api_version = json
            .get("apiVersion")
            .and_then(|v| v.as_str())
            .ok_or_else(|| crate::error::Error::Message("missing apiVersion".into()))?;
        let kind_str = json
            .get("kind")
            .and_then(|v| v.as_str())
            .ok_or_else(|| crate::error::Error::Message("missing kind".into()))?
            .to_string();
        let metadata = json
            .get("metadata")
            .and_then(|m| m.as_object())
            .ok_or_else(|| crate::error::Error::Message("missing metadata".into()))?;
        let name = metadata
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| crate::error::Error::Message("missing metadata.name".into()))?
            .to_string();
        let namespace = metadata
            .get("namespace")
            .and_then(|v| v.as_str())
            .unwrap_or(default_namespace)
            .to_string();

        let (group, version) = parse_api_version(api_version)?;
        let gvk = GroupVersionKind::gvk(&group, &version, &kind_str);
        let (ar, caps) = discovery.resolve_gvk(&gvk).ok_or_else(|| {
            crate::error::Error::Message(format!(
                "unknown apiVersion/kind: {api_version} {kind_str}"
            ))
        })?;

        let api = if caps.scope == Scope::Cluster {
            Api::<DynamicObject>::all_with(client.clone(), &ar)
        } else {
            Api::<DynamicObject>::namespaced_with(client.clone(), &namespace, &ar)
        };

        prepared.push((api, kind_str, name, json));
    }

    // Second pass: apply in order.
    let mut applied = Vec::new();
    for (api, kind_str, name, json) in prepared {
        let pp = if force {
            PatchParams::apply("rusticlens").force()
        } else {
            PatchParams::apply("rusticlens")
        };
        match api.patch(&name, &pp, &Patch::Apply(json)).await {
            Ok(_) => applied.push(format!("{kind_str}/{name}")),
            Err(err) => {
                return Err(crate::error::Error::Message(format!(
                    "applied [{}]; failed {kind_str}/{name}: {err}",
                    applied.join(", ")
                )));
            }
        }
    }

    Ok(applied)
}

fn parse_api_version(api_version: &str) -> Result<(String, String)> {
    if let Some((group, version)) = api_version.split_once('/') {
        Ok((group.to_string(), version.to_string()))
    } else {
        Ok((String::new(), api_version.to_string()))
    }
}

pub async fn list_crd_targets(client: &Client) -> Result<Vec<CrdTarget>> {
    crd::list_crds(client).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_job_name_fits_kubernetes_limit() {
        let long = "a".repeat(60);
        let name = super::manual_job_name(&long);
        assert!(name.len() <= 63, "got {} chars: {name}", name.len());
        assert!(name.ends_with(&name[name.len() - 14..]));
    }

    #[test]
    fn kubectl_exec_formats_command() {
        let cmd = kubectl_exec_command("default", "api-123", Some("app"));
        assert!(cmd.contains("kubectl exec"));
        assert!(cmd.contains("-c 'app'"));
        assert!(cmd.contains("'api-123'"));
        assert!(cmd.contains("sh -c"));
        assert!(cmd.contains(POD_SHELL_WRAPPER));
    }
}
