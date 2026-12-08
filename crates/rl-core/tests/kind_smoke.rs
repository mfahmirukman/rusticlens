//! Live kind smoke test for CI.
//!
//! Run locally:
//!   RUSTICLENS_KIND_E2E=1 cargo test -p rl-core --test kind_smoke -- --ignored --nocapture
//! Requires `KUBECONFIG` pointing at a reachable cluster (kind in CI).

use k8s_openapi::api::core::v1::{ConfigMap, Namespace};
use kube::api::{Api, DeleteParams, ObjectMeta, PostParams};

#[tokio::test]
#[ignore = "requires a live kind cluster (set RUSTICLENS_KIND_E2E=1)"]
async fn kind_api_create_get_delete_roundtrip() {
    if std::env::var("RUSTICLENS_KIND_E2E").as_deref() != Ok("1") {
        eprintln!("RUSTICLENS_KIND_E2E != 1; skipping");
        return;
    }

    let config = kube::Config::infer().await.expect("kubeconfig");
    let client = kube::Client::try_from(config).expect("client");

    let ns_name = "rusticlens-e2e";
    let namespaces: Api<Namespace> = Api::all(client.clone());
    let namespace = Namespace {
        metadata: ObjectMeta {
            name: Some(ns_name.into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let _ = namespaces.create(&PostParams::default(), &namespace).await;

    let configmaps: Api<ConfigMap> = Api::namespaced(client.clone(), ns_name);
    let configmap = ConfigMap {
        metadata: ObjectMeta {
            name: Some("smoke".into()),
            ..Default::default()
        },
        data: Some(std::collections::BTreeMap::from([(
            "k".to_string(),
            "v".to_string(),
        )])),
        ..Default::default()
    };
    configmaps
        .create(&PostParams::default(), &configmap)
        .await
        .expect("create configmap");

    let fetched = configmaps.get("smoke").await.expect("get configmap");
    assert_eq!(
        fetched
            .data
            .as_ref()
            .and_then(|data| data.get("k"))
            .map(String::as_str),
        Some("v")
    );

    let _ = configmaps.delete("smoke", &DeleteParams::default()).await;
    let _ = namespaces.delete(ns_name, &DeleteParams::default()).await;
}
