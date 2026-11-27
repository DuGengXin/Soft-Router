//! Backup and restore generated configuration files.

use crate::{CoreError, Paths};
use std::fs;

pub(super) fn backup_generated(paths: &Paths) -> Result<Option<std::path::PathBuf>, CoreError> {
    if paths.generated_dir.exists() {
        let dest = paths.backup_dir.join(format!("gen-{}", crate::unix_now()));
        copy_dir(&paths.generated_dir, &dest)?;
        return Ok(Some(dest));
    }
    Ok(None)
}

pub(super) fn restore_generated(paths: &Paths, backup: &std::path::Path) -> Result<(), CoreError> {
    if paths.generated_dir.exists() {
        fs::remove_dir_all(&paths.generated_dir)?;
    }
    copy_dir(backup, &paths.generated_dir)?;
    disable_restored_xray_mux(&paths.generated_dir.join("xray.json"))
}

fn disable_restored_xray_mux(path: &std::path::Path) -> Result<(), CoreError> {
    if !path.exists() {
        return Ok(());
    }
    let mut config: serde_json::Value = serde_json::from_slice(&fs::read(path)?)
        .map_err(|error| CoreError::ConfigParse(error.to_string()))?;
    if let Some(outbounds) = config
        .get_mut("outbounds")
        .and_then(serde_json::Value::as_array_mut)
    {
        for outbound in outbounds {
            if outbound["protocol"] == "vless" {
                outbound["mux"] = serde_json::json!({"enabled": false});
            }
        }
    }
    let rendered = serde_json::to_vec_pretty(&config)
        .map_err(|error| CoreError::ConfigParse(error.to_string()))?;
    fs::write(path, rendered)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn copy_dir(src: &std::path::Path, dst: &std::path::Path) -> Result<(), CoreError> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Paths, fs, restore_generated};

    #[test]
    fn rollback_restore_disables_mux_in_previous_xray_file() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gateway-kit-mux-rollback-{unique}"));
        let paths = Paths::from_root(root.clone());
        let backup = paths.backup_dir.join("previous");
        fs::create_dir_all(&backup).expect("create backup");
        fs::write(
            backup.join("xray.json"),
            r#"{"outbounds":[{"protocol":"vless","mux":{"enabled":true,"concurrency":8,"xudpConcurrency":8}}]}"#,
        )
        .expect("write previous xray file");

        restore_generated(&paths, &backup).expect("restore generated files");

        let config: serde_json::Value = serde_json::from_slice(
            &fs::read(paths.generated_dir.join("xray.json")).expect("read restored xray file"),
        )
        .expect("parse restored xray file");
        assert_eq!(config["outbounds"][0]["mux"]["enabled"], false);
        assert!(config["outbounds"][0]["mux"].get("concurrency").is_none());
        assert!(
            config["outbounds"][0]["mux"]
                .get("xudpConcurrency")
                .is_none()
        );

        fs::remove_dir_all(root).expect("remove test files");
    }
}
