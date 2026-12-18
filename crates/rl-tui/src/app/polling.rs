use super::prelude::*;
use super::*;

impl TuiApp {
    pub async fn load_kind_rows_async(&mut self) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let kind = self.active_kind;
        if kind.uses_watch() {
            return;
        }
        if kind == ResourceKind::Crd {
            if self.crd_targets.is_empty() {
                self.rows.clear();
                self.status_message = "No CRDs in cluster".into();
                return;
            }
            let idx = self
                .selected_crd_index
                .min(self.crd_targets.len().saturating_sub(1));
            let target = self.crd_targets[idx].clone();
            let mut guard = manager.write().await;
            guard.set_selected_crd(Some(target));
            drop(guard);
        }
        let key = self.kind_cache_key(kind);
        let cached = self.kind_row_cache.get(&key).cloned();
        match &cached {
            Some(rows) => {
                self.rows = rows.clone();
                if self.selected >= self.rows.len() {
                    self.selected = self.rows.len().saturating_sub(1);
                }
                self.clamp_table_selection();
            }
            None => {
                // No cache yet: clear stale rows from the previous kind so we don't
                // render Pods under a "CRD instances" header while loading.
                self.rows.clear();
                self.selected = 0;
            }
        }
        let label = kind.label();
        self.status_message = if cached.is_some() {
            format!("{label} — refreshing…")
        } else {
            format!("Loading {label}…")
        };
        // Abort any prior in-flight kind load so we don't apply stale results.
        if let Some(prev) = self.kind_load.take() {
            prev.handle.abort();
        }
        let work_kind = kind;
        // Clone the scope under a brief read lock, then do the network call with
        // no manager lock held (a slow Helm/CRD list must not block context switches).
        let (client, namespace, selected_crd) = {
            let guard = manager.read().await;
            guard.list_scope()
        };
        let handle = tokio::spawn(async move {
            ClusterManager::list_rows_in_scope(
                &client,
                &namespace,
                work_kind,
                selected_crd.as_ref(),
            )
            .await
        });
        self.kind_load = Some(KindLoad {
            kind,
            crd_name: key.2.clone(),
            handle,
        });
        self.update_status_from_rows();
    }

    /// Poll the in-flight non-watch kind load. On completion: update the cache and,
    /// if still viewing that kind, render fresh rows.
    pub async fn poll_kind_load(&mut self) {
        let finished = self
            .kind_load
            .as_ref()
            .map(|l| l.handle.is_finished())
            .unwrap_or(false);
        if !finished {
            return;
        }
        let Some(load) = self.kind_load.take() else {
            return;
        };
        let KindLoad {
            kind,
            crd_name,
            handle,
        } = load;
        match handle.await {
            Ok(Ok(rows)) => {
                let key = (kind, self.active_namespace.clone(), crd_name.clone());
                // Bound the non-watch row cache (Helm/CRD) so many namespaces do
                // not grow it without limit.
                const KIND_CACHE_MAX: usize = 4;
                if self.kind_row_cache.len() >= KIND_CACHE_MAX
                    && !self.kind_row_cache.contains_key(&key)
                {
                    if let Some(oldest) = self.kind_row_cache.keys().next().cloned() {
                        self.kind_row_cache.remove(&oldest);
                    }
                }
                self.kind_row_cache.insert(key, rows.clone());
                if self.active_kind == kind {
                    self.rows = rows;
                    if self.selected >= self.rows.len() {
                        self.selected = self.rows.len().saturating_sub(1);
                    }
                    self.clamp_table_selection();
                    self.status_message.clear();
                    self.error_message = None;
                    self.update_status_from_rows();
                }
            }
            Ok(Err(err)) => {
                if self.active_kind == kind {
                    self.error_message = Some(err.user_message());
                    self.status_message.clear();
                }
            }
            Err(err) => {
                if self.active_kind == kind {
                    self.error_message = Some(format!("Kind load task failed: {err}"));
                    self.status_message.clear();
                }
            }
        }
    }

    /// Non-blocking poll: if the in-flight op finished, apply its result.
    pub async fn poll_pending_op(&mut self) {
        let Some(op) = self.pending_op.as_ref() else {
            return;
        };
        let finished = match op {
            PendingOp::SwitchContext { handle, .. } => handle.is_finished(),
            PendingOp::SwitchNamespace { handle, .. } => handle.is_finished(),
            PendingOp::LoadDetail { handle, .. } => handle.is_finished(),
            PendingOp::FetchContainers { handle, .. } => handle.is_finished(),
            PendingOp::FetchServicePods { handle, .. } => handle.is_finished(),
            PendingOp::Refresh { handle } => handle.is_finished(),
            PendingOp::RefreshDashboard { handle } => handle.is_finished(),
        };
        if !finished {
            return;
        }
        let Some(op) = self.pending_op.take() else {
            return;
        };
        match op {
            PendingOp::SwitchContext { context, handle } => match handle.await {
                Ok(outcome) => {
                    self.apply_switch_context(&context, outcome).await;
                }
                Err(err) => {
                    self.error_message = Some(format!("Context switch task failed: {err}"));
                    self.status_message.clear();
                }
            },
            PendingOp::SwitchNamespace { namespace, handle } => match handle.await {
                Ok(outcome) => {
                    self.apply_switch_namespace(&namespace, outcome);
                }
                Err(err) => {
                    self.error_message = Some(format!("Namespace switch task failed: {err}"));
                    self.status_message.clear();
                }
            },
            PendingOp::LoadDetail { handle, .. } => match handle.await {
                Ok(outcome) => {
                    self.apply_load_detail(outcome);
                }
                Err(err) => {
                    self.error_message = Some(format!("Describe task failed: {err}"));
                    self.status_message.clear();
                }
            },
            PendingOp::FetchContainers {
                pod_name,
                external,
                handle,
            } => match handle.await {
                Ok(outcome) => {
                    self.apply_fetch_containers(pod_name, external, outcome);
                }
                Err(err) => {
                    self.error_message = Some(format!("Container list task failed: {err}"));
                    self.status_message.clear();
                }
            },
            PendingOp::FetchServicePods {
                service_name,
                external,
                handle,
            } => match handle.await {
                Ok(outcome) => {
                    self.apply_fetch_service_pods(service_name, external, outcome);
                }
                Err(err) => {
                    self.error_message = Some(format!("Service pod list task failed: {err}"));
                    self.status_message.clear();
                }
            },
            PendingOp::Refresh { handle } => match handle.await {
                Ok(outcome) => {
                    self.apply_refresh(outcome).await;
                }
                Err(err) => {
                    self.error_message = Some(format!("Refresh task failed: {err}"));
                    self.status_message.clear();
                }
            },
            PendingOp::RefreshDashboard { handle } => match handle.await {
                Ok(Ok(dashboard)) => {
                    self.dashboard = Some(dashboard);
                    self.error_message = None;
                    self.status_message = "Overview refreshed".into();
                }
                Ok(Err(err)) => {
                    self.error_message = Some(err.user_message());
                    self.status_message.clear();
                }
                Err(err) => {
                    self.error_message = Some(format!("Overview refresh task failed: {err}"));
                    self.status_message.clear();
                }
            },
        }
    }

    /// Drain a pending log-open request set by a finished fetch op.
    pub async fn flush_pending_log_open(&mut self) {
        let Some(req) = self.pending_open_log.take() else {
            return;
        };
        match req {
            PendingLogOpen::Pod {
                pod_name,
                container,
            } => {
                self.open_log_view(pod_name, container).await;
            }
            PendingLogOpen::MultiPod { title, pod_names } => {
                self.open_multi_pod_log_view(title, pod_names).await;
            }
        }
    }

    pub async fn refresh(&mut self) {
        self.spawn_full_refresh().await;
    }

    pub async fn spawn_full_refresh(&mut self) {
        if self.busy_soft_refuse() {
            return;
        }
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let kind = self.active_kind;
        let context = self.active_context.clone();
        self.status_message = "Refreshing…".into();
        self.error_message = None;
        let handle = tokio::spawn(async move { refresh_work(manager, kind, context).await });
        self.pending_op = Some(PendingOp::Refresh { handle });
    }

    pub(super) async fn apply_refresh(&mut self, outcome: RefreshOutcome) {
        match outcome {
            Ok(result) => {
                self.contexts = result.contexts;
                self.context_index = self
                    .contexts
                    .iter()
                    .position(|c| c == self.active_context.as_str())
                    .unwrap_or(0);
                self.update_namespace_cache(&self.active_context.clone(), result.namespaces);
                self.namespace_index = result.namespace_index;
                if let Some(ns) = self.namespaces.get(result.namespace_index) {
                    self.active_namespace = ns.clone();
                }
                self.rows = result.rows;
                self.last_snapshot = None;
                if self.selected >= self.rows.len() {
                    self.selected = self.rows.len().saturating_sub(1);
                }
                self.clamp_table_selection();
                self.error_message = None;
                self.update_status_from_rows();
            }
            Err(err) => {
                self.error_message = Some(err.user_message());
                self.status_message.clear();
            }
        }
    }

    /// Lightweight row reload for mutating actions (delete, scale, etc.).
    pub async fn reload_rows(&mut self) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let kind = self.active_kind;
        if kind == ResourceKind::Crd && !self.crd_targets.is_empty() {
            let idx = self
                .selected_crd_index
                .min(self.crd_targets.len().saturating_sub(1));
            let target = self.crd_targets[idx].clone();
            let mut guard = manager.write().await;
            guard.set_selected_crd(Some(target));
            drop(guard);
        }
        if kind.uses_watch() {
            match manager.read().await.list_rows(kind).await {
                Ok(rows) => {
                    self.rows = rows;
                    self.last_snapshot = None;
                    self.error_message = None;
                    self.update_status_from_rows();
                }
                Err(err) => {
                    self.rows.clear();
                    self.error_message = Some(err.user_message());
                }
            }
            if self.selected >= self.rows.len() {
                self.selected = self.rows.len().saturating_sub(1);
            }
            self.clamp_table_selection();
        } else {
            // Non-watch: invalidate cache so the background fetch is authoritative.
            let key = self.kind_cache_key(kind);
            self.kind_row_cache.remove(&key);
            self.load_kind_rows_async().await;
        }
    }

    pub fn push_notification(&mut self, message: String) {
        self.status_message = format!("⚠ {message}");
        self.notifications.push_back(message);
        while self.notifications.len() > 100 {
            self.notifications.pop_front();
        }
    }

    /// Surface background watch restarts (previously only written to the log).
    pub fn poll_notifications(&mut self) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let messages = {
            let Ok(guard) = manager.try_read() else {
                return;
            };
            guard.drain_watch_events()
        };
        for message in messages {
            self.push_notification(message);
        }
    }

    /// Detect kubectl port-forward processes that exited on their own, restarting
    /// them up to three times (pods restarting / transient disconnects).
    pub fn poll_port_forward_health(&mut self) {
        let mut dead = Vec::new();
        let mut notes = Vec::new();
        for (id, session) in self.port_forwards.iter_mut() {
            let PortForwardSession::Kubectl(forward) = session else {
                continue;
            };
            match forward.child.try_wait() {
                Ok(Some(status)) => {
                    if forward.restarts < 3 {
                        match rl_core::spawn_kubectl_port_forward(
                            &forward.namespace,
                            forward.kind,
                            &forward.name,
                            forward.local_port,
                            forward.remote_port,
                        ) {
                            Ok(child) => {
                                forward.child = child;
                                forward.restarts += 1;
                                notes.push(format!(
                                    "port-forward #{id} restarted after exit ({status})"
                                ));
                            }
                            Err(err) => dead.push((
                                *id,
                                format!("{status}; restart failed: {}", err.user_message()),
                            )),
                        }
                    } else {
                        dead.push((*id, format!("{status}; restart limit reached")));
                    }
                }
                Err(err) => dead.push((*id, err.to_string())),
                Ok(None) => {}
            }
        }
        for (id, status) in dead {
            if let Some(session) = self.port_forwards.remove(&id) {
                session.stop();
            }
            self.port_forward_entries.retain(|entry| entry.id != id);
            notes.push(format!("port-forward #{id} exited ({status})"));
        }
        for note in notes {
            self.push_notification(note);
        }
    }

    pub fn poll_snapshots(&mut self) {
        let Some(manager) = self.manager.as_ref() else {
            return;
        };
        let kind = self.active_kind;
        if !kind.uses_watch() {
            return;
        }
        let Ok(guard) = manager.try_read() else {
            return;
        };
        // Cheap revision check: avoid cloning the whole table every 50ms, and
        // replace on *any* store change (ready/restarts/cpu/memory, not just name/status).
        let revision = guard.revision(kind);
        let key = (kind, revision);
        if self.last_snapshot == Some(key) {
            return;
        }
        let snapshot = guard.snapshot(kind);
        drop(guard);
        if snapshot.revision != revision {
            // A newer update landed between revision() and snapshot(); retry next tick.
            return;
        }
        self.last_snapshot = Some(key);
        self.rows = snapshot.rows;
        if self.selected >= self.rows.len() {
            self.selected = self.rows.len().saturating_sub(1);
        }
        self.clamp_table_selection();
    }
}
