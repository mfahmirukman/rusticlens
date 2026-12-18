use std::path::{Path, PathBuf};

use kube::config::Kubeconfig;
use kube::{Client, Config};

use crate::error::{Error, Result};
use crate::settings::load_settings;

/// Serializes tests that mutate the process-wide `KUBECONFIG` variable.
#[cfg(test)]
pub(crate) static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Load kubeconfig from the default path or `KUBECONFIG`, merged with saved extra paths.
pub fn load_kubeconfig() -> Result<Kubeconfig> {
    let mut config = kube::config::Kubeconfig::read().map_err(Error::from)?;
    for path in &load_settings().extra_kubeconfig_paths {
        let path = Path::new(path);
        if path.exists() {
            let extra = Kubeconfig::read_from(path).map_err(Error::from)?;
            config = Kubeconfig::merge(config, extra).map_err(Error::from)?;
        }
    }
    Ok(config)
}

/// Resolve the kubeconfig file path.
pub fn kubeconfig_path() -> PathBuf {
    if let Ok(path) = std::env::var("KUBECONFIG") {
        let first = path.split(':').next().unwrap_or(&path);
        return PathBuf::from(first);
    }
    dirs_home().join(".kube").join("config")
}

fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            tracing::warn!("HOME is not set; using the temp directory for kubeconfig lookup");
            std::env::temp_dir()
        })
}

/// Build a client config for a named context.
pub async fn config_for_context(context: &str) -> Result<Config> {
    let mut kubeconfig = load_kubeconfig()?;
    // TUI/GUI owns stdin. Default kube exec auth inherits the tty and steals key
    // presses (so `q` cannot quit while connecting). Force non-interactive exec
    // unless the user explicitly opts in for device-code/browser auth flows.
    let interactive = exec_interactive_allowed();
    if !interactive {
        disable_interactive_exec(&mut kubeconfig);
    }
    kubeconfig.current_context = Some(context.to_string());
    let mut config = Config::from_custom_kubeconfig(
        kubeconfig,
        &kube::config::KubeConfigOptions {
            context: Some(context.to_string()),
            ..Default::default()
        },
    )
    .await
    .map_err(Error::from)?;
    if !interactive {
        if let Some(exec) = config.auth_info.exec.as_mut() {
            exec.interactive_mode = Some(kube::config::ExecInteractiveMode::Never);
        }
    }
    Ok(config)
}

/// `RUSTICLENS_EXEC_INTERACTIVE=1` allows exec credential plugins to prompt
/// (device-code/browser auth). Off by default so the TUI keeps stdin.
fn exec_interactive_allowed() -> bool {
    matches!(
        std::env::var("RUSTICLENS_EXEC_INTERACTIVE").as_deref(),
        Ok("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

/// Guard returned by an [`InteractiveExecHook`]; dropping it releases the
/// front-end terminal back to the UI.
pub type InteractiveExecGuard = Box<dyn std::any::Any + Send>;
type InteractiveExecHook = std::sync::Arc<dyn Fn() -> InteractiveExecGuard + Send + Sync>;

static INTERACTIVE_EXEC_HOOK: std::sync::OnceLock<InteractiveExecHook> = std::sync::OnceLock::new();

/// Register how the front-end yields its terminal to an interactive exec
/// credential plugin (for example the TUI's raw-mode/alternate-screen suspend).
pub fn set_interactive_exec_hook(hook: impl Fn() -> InteractiveExecGuard + Send + Sync + 'static) {
    let _ = INTERACTIVE_EXEC_HOOK.set(std::sync::Arc::new(hook));
}

fn needs_interactive_terminal(config: &Config) -> bool {
    exec_interactive_allowed()
        && config.auth_info.exec.as_ref().is_some_and(|exec| {
            exec.interactive_mode != Some(kube::config::ExecInteractiveMode::Never)
        })
}

/// Build a client from a resolved config. When interactive exec prompts are
/// enabled and the plugin can prompt, the front-end terminal is released around
/// the synchronous exec-plugin invocation.
pub fn client_from_config(config: Config) -> std::result::Result<Client, kube::Error> {
    let _guard = if needs_interactive_terminal(&config) {
        INTERACTIVE_EXEC_HOOK.get().map(|hook| hook())
    } else {
        None
    };
    Client::try_from(config)
}

fn disable_interactive_exec(kubeconfig: &mut Kubeconfig) {
    for named in &mut kubeconfig.auth_infos {
        if let Some(auth) = named.auth_info.as_mut() {
            if let Some(exec) = auth.exec.as_mut() {
                exec.interactive_mode = Some(kube::config::ExecInteractiveMode::Never);
            }
        }
    }
}

/// List all context names from kubeconfig.
pub fn list_contexts() -> Result<Vec<String>> {
    let kubeconfig = load_kubeconfig()?;
    Ok(kubeconfig
        .contexts
        .iter()
        .map(|ctx| ctx.name.clone())
        .collect())
}

/// Return the current context from kubeconfig, if set.
pub fn current_context_name() -> Result<Option<String>> {
    let kubeconfig = load_kubeconfig()?;
    Ok(kubeconfig.current_context)
}

/// Whether a context's cluster and user entries exist in kubeconfig.
pub fn context_is_usable(context: &str) -> bool {
    let Ok(kubeconfig) = load_kubeconfig() else {
        return false;
    };
    kubeconfig_context_is_usable(&kubeconfig, context)
}

fn kubeconfig_context_is_usable(kubeconfig: &kube::config::Kubeconfig, context: &str) -> bool {
    let Some(ctx) = kubeconfig.contexts.iter().find(|c| c.name == context) else {
        return false;
    };
    let Some(inner) = &ctx.context else {
        return false;
    };
    let cluster_ok = kubeconfig.clusters.iter().any(|c| c.name == inner.cluster);
    let user_ok = inner
        .user
        .as_ref()
        .is_some_and(|user| kubeconfig.auth_infos.iter().any(|u| u.name == *user));
    cluster_ok && user_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kubeconfig_path_has_default() {
        let path = kubeconfig_path();
        assert!(
            path.to_string_lossy().contains("config") || path.to_string_lossy().contains("kube")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn interactive_exec_yields_terminal_only_when_enabled() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let _env = ENV_LOCK.lock().await;
        static HOOK_CALLS: AtomicUsize = AtomicUsize::new(0);
        set_interactive_exec_hook(|| {
            HOOK_CALLS.fetch_add(1, Ordering::SeqCst);
            Box::new(())
        });

        let dir = std::env::temp_dir().join(format!(
            "rusticlens-interactive-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let info = dir.join("exec-info");
        let plugin = dir.join("plugin.sh");
        std::fs::write(
            &plugin,
            format!(
                "#!/bin/sh\nprintf '%s' \"$KUBERNETES_EXEC_INFO\" > {}\nexp=$(date -u -d '+1 hour' +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -v+1H +%Y-%m-%dT%H:%M:%SZ)\nprintf '{{\"apiVersion\":\"client.authentication.k8s.io/v1\",\"kind\":\"ExecCredential\",\"status\":{{\"token\":\"tok\",\"expirationTimestamp\":\"%s\"}}}}' \"$exp\"\n",
                info.display()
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

        let prev_kubeconfig = std::env::var_os("KUBECONFIG");
        let prev_interactive = std::env::var_os("RUSTICLENS_EXEC_INTERACTIVE");
        std::env::set_var("KUBECONFIG", &kubeconfig);
        std::env::set_var("RUSTICLENS_EXEC_INTERACTIVE", "1");

        let config = config_for_context("tst").await.unwrap();
        assert!(needs_interactive_terminal(&config));
        let before = HOOK_CALLS.load(Ordering::SeqCst);
        client_from_config(config).unwrap();
        let enabled_calls = HOOK_CALLS.load(Ordering::SeqCst);
        let enabled_info = std::fs::read_to_string(&info).unwrap();

        std::env::remove_var("RUSTICLENS_EXEC_INTERACTIVE");
        let config = config_for_context("tst").await.unwrap();
        assert!(!needs_interactive_terminal(&config));
        client_from_config(config).unwrap();
        let disabled_calls = HOOK_CALLS.load(Ordering::SeqCst);
        let disabled_info = std::fs::read_to_string(&info).unwrap();

        match prev_kubeconfig {
            Some(v) => std::env::set_var("KUBECONFIG", v),
            None => std::env::remove_var("KUBECONFIG"),
        }
        match prev_interactive {
            Some(v) => std::env::set_var("RUSTICLENS_EXEC_INTERACTIVE", v),
            None => std::env::remove_var("RUSTICLENS_EXEC_INTERACTIVE"),
        }
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(
            enabled_calls,
            before + 1,
            "hook must run for interactive exec"
        );
        assert_eq!(
            disabled_calls, enabled_calls,
            "hook must not run when disabled"
        );
        assert!(
            enabled_info.contains("\"interactive\":true"),
            "{enabled_info}"
        );
        assert!(
            disabled_info.contains("\"interactive\":false"),
            "{disabled_info}"
        );
    }
}
