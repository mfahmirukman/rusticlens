# Roadmap

## v0.1 (done)

- [x] egui MVP: contexts, namespaces, pods/deployments/services/configmaps/namespaces
- [x] YAML describe, pod logs, delete, kubectl exec copy
- [x] kube-rs watchers, CI pipeline

## v0.2 (done)

- [x] Events panel for selected resources
- [x] Container picker for multi-container pod logs
- [x] Status bar with connection summary
- [x] Persist UI state (context, namespace, kind, container)
- [x] StatefulSets, Jobs, Ingresses, Secrets, Nodes
- [x] Port-forward (kubectl-based)
- [x] External terminal for kubectl exec
- [x] CRD browser
- [x] Command palette (Ctrl+K)
- [x] Helm release listing
- [x] Pod metrics (metrics-server)
- [x] Plugin registry skeleton
- [x] TUI (`rl-tui` with ratatui)
- [x] Documentation (README, ARCHITECTURE, DEVELOPMENT, ROADMAP)
- [x] Detail panel search and selectable describe/events text
- [x] 50/50 log panel split until user resizes

## v0.3 (done)

- [x] Apply YAML from editor (server-side apply via command palette)
- [x] Replica scaling for Deployments and StatefulSets (context menu + dialog)
- [x] Rollout restart for Deployments and StatefulSets
- [x] Log export (copy to clipboard + save to file)
- [x] Log search in GUI panel (filter, highlight, `/` focus, Enter navigation)
- [x] Dark/light theme toggle (command palette, persisted in settings)
- [x] Multi-kubeconfig merge UI (extra paths in cluster settings, reload contexts)
- [x] TUI: logs streaming, context switcher

## v0.4 (done)

- [x] Aggregated cluster dashboard (node pressure, cluster-wide pod counts on Overview)
- [x] Network policy viewer (Network Policies in sidebar)
- [x] PVC / StorageClass browser (Storage section)
- [x] RBAC viewer (Roles, Role Bindings, Cluster Roles, Cluster Role Bindings)
- [x] Favorites / pinned resources (sidebar + context menu, persisted)

## v0.5 (done)

- [x] Plugin loading via TOML manifests in `~/.config/rusticlens/plugins/`
- [x] Built-in port-forward without kubectl subprocess (kube-rs WebSocket)
- [x] Embedded terminal (optional `embedded-terminal` feature flag)
- [x] Multi-cluster tabs (context tab bar + persisted open tabs)
- [x] Packaging scaffolds: Flatpak, .deb, Homebrew formula

## v0.6 (done)

- [x] TUI: pod/service logs pop out to a new terminal window, preferring the emulator hosting the session
- [x] TUI: configurable YAML editor (`--editor`) with first-run picker
- [x] TUI: full cursor editing in input dialogs, immediate redraw after editor returns
- [x] TUI: non-blocking kind loads; mouse modes restored on quit/SIGTERM/kill
- [x] Shared cluster manager between GUI and TUI with on-disk cache and soft-refuse on stacked exclusive ops
- [x] Reliability hardening: locks released during network I/O, bounded tasks, safer config writes

## v0.7 (done)

- [x] GUI design-system rebuild: painter icon set, widget primitives, one top bar, 56px icon rail, per-resource sidebar icons
- [x] Bundled Inter + JetBrains Mono, Lens/Freelens-inspired dark palette
- [x] Log severity tint, YAML syntax tint, persisted row density (compact/comfortable)
- [x] Sortable tables, metrics charts, stable selection across refreshes
- [x] DaemonSets, ReplicaSets, HorizontalPodAutoscalers
- [x] 0.7.2/0.7.3 UX fixes: searchable namespace picker, log search jumps, fixed-width cluster settings, rail pins survive restarts, log panel hidden until a log tab is open

## Non-goals

- Replacing `kubectl` for scripting/automation
- Full Helm chart management (use `helm` CLI)
- 1:1 Freelens extension compatibility (Electron extension model does not port)
