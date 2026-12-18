use std::path::{Path, PathBuf};

use kube::config::Kubeconfig;
use kube::Config;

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
}
