use std::fs;
use std::process::Command;

use serde::Deserialize;

use crate::plugins::{PluginRegistry, RusticlensPlugin};

#[derive(Debug, Clone, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Shell command invoked on cluster connect. Env: `RUSTICLENS_CONTEXT`.
    #[serde(default)]
    pub on_connect: Option<String>,
    /// Shell command invoked when leaving a context. Env: `RUSTICLENS_CONTEXT`.
    #[serde(default)]
    pub on_disconnect: Option<String>,
}

struct ManifestPlugin {
    manifest: PluginManifest,
}

impl RusticlensPlugin for ManifestPlugin {
    fn name(&self) -> &str {
        &self.manifest.name
    }

    fn on_cluster_connected(&self, context: &str) -> Result<(), String> {
        let Some(cmd) = &self.manifest.on_connect else {
            return Ok(());
        };
        spawn_hook(&self.manifest.name, cmd, context)
    }

    fn on_cluster_disconnected(&self, context: &str) -> Result<(), String> {
        let Some(cmd) = &self.manifest.on_disconnect else {
            return Ok(());
        };
        spawn_hook(&self.manifest.name, cmd, context)
    }
}

/// Run a plugin hook with output captured to `~/.cache/rusticlens/plugins/<name>.log`,
/// reaping the child (no zombies) with a 60s cap. Never writes to the tty, since
/// that corrupts ratatui/egui.
fn spawn_hook(plugin: &str, cmd: &str, context: &str) -> Result<(), String> {
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg(cmd)
        .env("RUSTICLENS_CONTEXT", context)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());

    if let Some(path) = plugin_log_path(plugin) {
        if let Ok(file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            if let Ok(err) = file.try_clone() {
                command.stdout(std::process::Stdio::from(file));
                command.stderr(std::process::Stdio::from(err));
            }
        }
    }

    let mut child = command.spawn().map_err(|err| err.to_string())?;
    let name = plugin.to_string();
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    tracing::info!(plugin = %name, %status, "plugin hook finished");
                    break;
                }
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    tracing::warn!(plugin = %name, "plugin hook timed out after 60s");
                    break;
                }
            }
        }
    });
    Ok(())
}

fn plugin_log_path(name: &str) -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".cache"))
        })
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("rusticlens").join("plugins");
    std::fs::create_dir_all(&dir).ok()?;
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    Some(dir.join(format!("{safe}.log")))
}

pub fn plugins_dir() -> std::path::PathBuf {
    crate::settings::settings_path()
        .parent()
        .map(|p| p.join("plugins"))
        .unwrap_or_else(|| std::path::PathBuf::from(".config/rusticlens/plugins"))
}

pub fn load_manifest_plugins(registry: &mut PluginRegistry) {
    let dir = plugins_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            tracing::warn!("plugin: failed to read {}", path.display());
            continue;
        };
        match toml::from_str::<PluginManifest>(&content) {
            Ok(manifest) => {
                tracing::info!("loaded plugin {}", manifest.name);
                registry.register(Box::new(ManifestPlugin { manifest }));
            }
            Err(err) => {
                tracing::warn!("plugin: invalid {}: {err}", path.display());
            }
        }
    }
}

pub fn example_manifest_path() -> std::path::PathBuf {
    plugins_dir().join("example.toml")
}

pub fn write_example_manifest_if_missing() {
    let dir = plugins_dir();
    let _ = fs::create_dir_all(&dir);
    let path = example_manifest_path();
    if path.exists() {
        return;
    }
    let example = r#"# rusticlens plugin manifest (TOML)
# Place .toml files in this directory to extend rusticlens.

name = "example"
description = "Logs when a cluster connection succeeds"

# Optional shell hooks (run in background via `sh -c`; output is written to
# ~/.cache/rusticlens/plugins/<name>.log)
on_connect = "echo \"rusticlens connected to $RUSTICLENS_CONTEXT\""
on_disconnect = "echo \"rusticlens leaving $RUSTICLENS_CONTEXT\""
"#;
    let _ = fs::write(path, example);
}

pub fn list_installed_plugins() -> Vec<PluginManifest> {
    let dir = plugins_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(manifest) = toml::from_str(&content) {
                out.push(manifest);
            }
        }
    }
    out
}

pub fn ensure_plugins_dir() {
    let _ = fs::create_dir_all(plugins_dir());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_manifest() {
        let raw = r#"
name = "demo"
on_connect = "echo hi"
"#;
        let m: PluginManifest = toml::from_str(raw).unwrap();
        assert_eq!(m.name, "demo");
        assert_eq!(m.on_connect.as_deref(), Some("echo hi"));
    }
}
