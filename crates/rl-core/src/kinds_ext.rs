use std::collections::BTreeMap;

use futures::StreamExt;
use k8s_openapi::api::apps::v1::{DaemonSet, ReplicaSet};
use k8s_openapi::api::autoscaling::v1::HorizontalPodAutoscaler;
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use k8s_openapi::api::networking::v1::NetworkPolicy;
use k8s_openapi::api::rbac::v1::{ClusterRole, ClusterRoleBinding, Role, RoleBinding};
use k8s_openapi::api::storage::v1::StorageClass;
use kube::api::{Api, ListParams};
use kube::runtime::watcher::{watcher, Config as WatchConfig, Event};
use kube::Client;

use crate::resources::{format_age, ResourceRow};
use crate::store::{apply_delta, WatchDelta};

pub fn networkpolicy_to_row(np: &NetworkPolicy, namespace: &str) -> ResourceRow {
    let name = np.metadata.name.clone().unwrap_or_default();
    let policy_types = np
        .spec
        .as_ref()
        .and_then(|s| s.policy_types.as_ref())
        .map(|t| t.join(", "))
        .unwrap_or_else(|| "-".into());
    let ingress = np
        .spec
        .as_ref()
        .and_then(|s| s.ingress.as_ref())
        .map(|r| r.len())
        .unwrap_or(0);
    let egress = np
        .spec
        .as_ref()
        .and_then(|s| s.egress.as_ref())
        .map(|r| r.len())
        .unwrap_or(0);

    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        policy_types,
        format!("in:{ingress} out:{egress}"),
        "-".into(),
        format_age(np.metadata.creation_timestamp.as_ref()),
    );
    row.controlled_by = np
        .spec
        .as_ref()
        .map(|s| {
            s.pod_selector
                .match_labels
                .as_ref()
                .map(|m| format!("{} labels", m.len()))
                .unwrap_or_else(|| "all pods".into())
        })
        .unwrap_or_else(|| "-".into());
    row
}

pub fn pvc_to_row(pvc: &PersistentVolumeClaim, namespace: &str) -> ResourceRow {
    let name = pvc.metadata.name.clone().unwrap_or_default();
    let phase = pvc
        .status
        .as_ref()
        .and_then(|s| s.phase.clone())
        .unwrap_or_else(|| "Pending".into());
    let capacity = pvc
        .status
        .as_ref()
        .and_then(|s| s.capacity.as_ref())
        .and_then(|c| c.get("storage"))
        .map(|q| q.0.clone())
        .unwrap_or_else(|| "-".into());
    let request = pvc
        .spec
        .as_ref()
        .and_then(|s| s.resources.as_ref())
        .and_then(|r| r.requests.as_ref())
        .and_then(|req| req.get("storage"))
        .map(|q| q.0.clone())
        .unwrap_or_else(|| "-".into());
    let storage_class = pvc
        .spec
        .as_ref()
        .and_then(|s| s.storage_class_name.clone())
        .unwrap_or_else(|| "-".into());

    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        phase.clone(),
        capacity,
        "-".into(),
        format_age(pvc.metadata.creation_timestamp.as_ref()),
    );
    row.memory = request;
    row.controlled_by = storage_class;
    row.status = phase;
    row
}

pub fn storageclass_to_row(sc: &StorageClass) -> ResourceRow {
    let name = sc.metadata.name.clone().unwrap_or_default();
    let provisioner = sc.provisioner.clone();
    let binding = sc
        .volume_binding_mode
        .clone()
        .unwrap_or_else(|| "Immediate".into());
    let reclaim = sc.reclaim_policy.clone().unwrap_or_else(|| "Delete".into());

    let mut row = ResourceRow::new(
        name,
        "-".into(),
        provisioner,
        binding,
        "-".into(),
        format_age(sc.metadata.creation_timestamp.as_ref()),
    );
    row.memory = reclaim;
    row
}

pub fn role_to_row(role: &Role, namespace: &str) -> ResourceRow {
    let name = role.metadata.name.clone().unwrap_or_default();
    let rules = role.rules.as_ref().map(|r| r.len()).unwrap_or(0);

    ResourceRow::new(
        name,
        namespace.to_string(),
        rules.to_string(),
        "Role".into(),
        "-".into(),
        format_age(role.metadata.creation_timestamp.as_ref()),
    )
}

pub fn rolebinding_to_row(rb: &RoleBinding, namespace: &str) -> ResourceRow {
    let name = rb.metadata.name.clone().unwrap_or_default();
    let subjects = rb.subjects.as_ref().map(|s| s.len()).unwrap_or(0);
    let role_ref = rb.role_ref.name.clone();

    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        subjects.to_string(),
        "Binding".into(),
        "-".into(),
        format_age(rb.metadata.creation_timestamp.as_ref()),
    );
    row.controlled_by = role_ref;
    row
}

pub fn clusterrole_to_row(cr: &ClusterRole) -> ResourceRow {
    let name = cr.metadata.name.clone().unwrap_or_default();
    let rules = cr.rules.as_ref().map(|r| r.len()).unwrap_or(0);

    ResourceRow::new(
        name,
        "-".into(),
        rules.to_string(),
        "ClusterRole".into(),
        "-".into(),
        format_age(cr.metadata.creation_timestamp.as_ref()),
    )
}

pub fn clusterrolebinding_to_row(crb: &ClusterRoleBinding) -> ResourceRow {
    let name = crb.metadata.name.clone().unwrap_or_default();
    let subjects = crb.subjects.as_ref().map(|s| s.len()).unwrap_or(0);
    let role_ref = crb.role_ref.name.clone();

    let mut row = ResourceRow::new(
        name,
        "-".into(),
        subjects.to_string(),
        "Binding".into(),
        "-".into(),
        format_age(crb.metadata.creation_timestamp.as_ref()),
    );
    row.controlled_by = role_ref;
    row
}

pub fn watch_networkpolicies(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<NetworkPolicy> = Api::namespaced(client, &namespace);
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(np)) | Ok(Event::InitApply(np)) => {
                WatchDelta::Upsert(Box::new(networkpolicy_to_row(&np, &namespace)))
            }
            Ok(Event::Delete(np)) => WatchDelta::Remove(np.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

pub fn watch_pvcs(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<PersistentVolumeClaim> = Api::namespaced(client, &namespace);
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(pvc)) | Ok(Event::InitApply(pvc)) => {
                WatchDelta::Upsert(Box::new(pvc_to_row(&pvc, &namespace)))
            }
            Ok(Event::Delete(pvc)) => WatchDelta::Remove(pvc.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

pub fn watch_storageclasses(client: Client) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<StorageClass> = Api::all(client);
    watcher(api, WatchConfig::default())
        .map(|event| match event {
            Ok(Event::Apply(sc)) | Ok(Event::InitApply(sc)) => {
                WatchDelta::Upsert(Box::new(storageclass_to_row(&sc)))
            }
            Ok(Event::Delete(sc)) => WatchDelta::Remove(sc.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

pub fn watch_roles(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<Role> = Api::namespaced(client, &namespace);
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(role)) | Ok(Event::InitApply(role)) => {
                WatchDelta::Upsert(Box::new(role_to_row(&role, &namespace)))
            }
            Ok(Event::Delete(role)) => WatchDelta::Remove(role.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

pub fn watch_rolebindings(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<RoleBinding> = Api::namespaced(client, &namespace);
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(rb)) | Ok(Event::InitApply(rb)) => {
                WatchDelta::Upsert(Box::new(rolebinding_to_row(&rb, &namespace)))
            }
            Ok(Event::Delete(rb)) => WatchDelta::Remove(rb.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

pub fn watch_clusterroles(client: Client) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<ClusterRole> = Api::all(client);
    watcher(api, WatchConfig::default())
        .map(|event| match event {
            Ok(Event::Apply(cr)) | Ok(Event::InitApply(cr)) => {
                WatchDelta::Upsert(Box::new(clusterrole_to_row(&cr)))
            }
            Ok(Event::Delete(cr)) => WatchDelta::Remove(cr.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

pub fn watch_clusterrolebindings(client: Client) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<ClusterRoleBinding> = Api::all(client);
    watcher(api, WatchConfig::default())
        .map(|event| match event {
            Ok(Event::Apply(crb)) | Ok(Event::InitApply(crb)) => {
                WatchDelta::Upsert(Box::new(clusterrolebinding_to_row(&crb)))
            }
            Ok(Event::Delete(crb)) => WatchDelta::Remove(crb.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

pub async fn list_networkpolicies(
    client: &Client,
    namespace: &str,
) -> crate::error::Result<Vec<ResourceRow>> {
    let api: Api<NetworkPolicy> = Api::namespaced(client.clone(), namespace);
    Ok(api
        .list(&ListParams::default())
        .await?
        .items
        .iter()
        .map(|np| networkpolicy_to_row(np, namespace))
        .collect())
}

pub async fn list_pvcs(client: &Client, namespace: &str) -> crate::error::Result<Vec<ResourceRow>> {
    let api: Api<PersistentVolumeClaim> = Api::namespaced(client.clone(), namespace);
    Ok(api
        .list(&ListParams::default())
        .await?
        .items
        .iter()
        .map(|pvc| pvc_to_row(pvc, namespace))
        .collect())
}

pub async fn list_storageclasses(client: &Client) -> crate::error::Result<Vec<ResourceRow>> {
    let api: Api<StorageClass> = Api::all(client.clone());
    Ok(api
        .list(&ListParams::default())
        .await?
        .items
        .iter()
        .map(storageclass_to_row)
        .collect())
}

pub async fn list_roles(
    client: &Client,
    namespace: &str,
) -> crate::error::Result<Vec<ResourceRow>> {
    let api: Api<Role> = Api::namespaced(client.clone(), namespace);
    Ok(api
        .list(&ListParams::default())
        .await?
        .items
        .iter()
        .map(|r| role_to_row(r, namespace))
        .collect())
}

pub async fn list_rolebindings(
    client: &Client,
    namespace: &str,
) -> crate::error::Result<Vec<ResourceRow>> {
    let api: Api<RoleBinding> = Api::namespaced(client.clone(), namespace);
    Ok(api
        .list(&ListParams::default())
        .await?
        .items
        .iter()
        .map(|rb| rolebinding_to_row(rb, namespace))
        .collect())
}

pub async fn list_clusterroles(client: &Client) -> crate::error::Result<Vec<ResourceRow>> {
    let api: Api<ClusterRole> = Api::all(client.clone());
    Ok(api
        .list(&ListParams::default())
        .await?
        .items
        .iter()
        .map(clusterrole_to_row)
        .collect())
}

pub async fn list_clusterrolebindings(client: &Client) -> crate::error::Result<Vec<ResourceRow>> {
    let api: Api<ClusterRoleBinding> = Api::all(client.clone());
    Ok(api
        .list(&ListParams::default())
        .await?
        .items
        .iter()
        .map(clusterrolebinding_to_row)
        .collect())
}

// ---------------------------------------------------------------------------
// DaemonSet / ReplicaSet / HorizontalPodAutoscaler
// ---------------------------------------------------------------------------

pub fn daemonset_to_row(ds: &DaemonSet, namespace: &str) -> ResourceRow {
    let name = ds.metadata.name.clone().unwrap_or_default();
    let status = ds.status.as_ref();
    let ready = status.map(|s| s.number_ready).unwrap_or(0);
    let desired = status.map(|s| s.desired_number_scheduled).unwrap_or(0);
    let phase = if desired > 0 && ready == desired {
        "Ready"
    } else {
        "Progressing"
    };
    ResourceRow::new(
        name,
        namespace.to_string(),
        format!("{ready}/{desired}"),
        phase.to_string(),
        "-".to_string(),
        format_age(ds.metadata.creation_timestamp.as_ref()),
    )
}

pub fn watch_daemonsets(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<DaemonSet> = Api::namespaced(client, &namespace);
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(ds)) | Ok(Event::InitApply(ds)) => {
                WatchDelta::Upsert(Box::new(daemonset_to_row(&ds, &namespace)))
            }
            Ok(Event::Delete(ds)) => WatchDelta::Remove(ds.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

pub fn replicaset_to_row(rs: &ReplicaSet, namespace: &str) -> ResourceRow {
    let name = rs.metadata.name.clone().unwrap_or_default();
    let status = rs.status.as_ref();
    let ready = status.and_then(|s| s.ready_replicas).unwrap_or(0);
    let desired = status
        .map(|s| s.replicas)
        .or_else(|| rs.spec.as_ref().and_then(|s| s.replicas))
        .unwrap_or(0);
    let phase = if desired > 0 && ready == desired {
        "Ready"
    } else {
        "Progressing"
    };
    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        format!("{ready}/{desired}"),
        phase.to_string(),
        "-".to_string(),
        format_age(rs.metadata.creation_timestamp.as_ref()),
    );
    row.controlled_by = rs
        .metadata
        .owner_references
        .as_ref()
        .and_then(|refs| refs.first())
        .map(|owner| owner.kind.clone())
        .unwrap_or_else(|| "-".into());
    row
}

pub fn watch_replicasets(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<ReplicaSet> = Api::namespaced(client, &namespace);
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(rs)) | Ok(Event::InitApply(rs)) => {
                WatchDelta::Upsert(Box::new(replicaset_to_row(&rs, &namespace)))
            }
            Ok(Event::Delete(rs)) => WatchDelta::Remove(rs.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}

pub fn hpa_to_row(hpa: &HorizontalPodAutoscaler, namespace: &str) -> ResourceRow {
    let name = hpa.metadata.name.clone().unwrap_or_default();
    let status = hpa.status.as_ref();
    let current = status.map(|s| s.current_replicas).unwrap_or(0);
    let desired = status.map(|s| s.desired_replicas).unwrap_or(0);
    let mut row = ResourceRow::new(
        name,
        namespace.to_string(),
        format!("{current}/{desired}"),
        "Active".to_string(),
        "-".to_string(),
        format_age(hpa.metadata.creation_timestamp.as_ref()),
    );
    if let Some(target) = hpa.spec.as_ref().map(|s| &s.scale_target_ref) {
        row.controlled_by = format!("{}/{}", target.kind, target.name);
    }
    row
}

pub fn watch_hpas(
    client: Client,
    namespace: String,
) -> impl futures::Stream<Item = Vec<ResourceRow>> {
    let api: Api<HorizontalPodAutoscaler> = Api::namespaced(client, &namespace);
    watcher(api, WatchConfig::default())
        .map(move |event| match event {
            Ok(Event::Apply(hpa)) | Ok(Event::InitApply(hpa)) => {
                WatchDelta::Upsert(Box::new(hpa_to_row(&hpa, &namespace)))
            }
            Ok(Event::Delete(hpa)) => WatchDelta::Remove(hpa.metadata.name.unwrap_or_default()),
            Ok(Event::Init) | Ok(Event::InitDone) => WatchDelta::Noop,
            Err(err) => {
                tracing::warn!(error = %err, "kubernetes watch error");
                WatchDelta::Noop
            }
        })
        .scan(BTreeMap::<String, ResourceRow>::new(), |map, delta| {
            apply_delta(map, delta);
            futures::future::ready(Some(map.values().cloned().collect()))
        })
}
