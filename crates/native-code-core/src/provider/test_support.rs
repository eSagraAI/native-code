//! Utilidades de tests que necesitan un proceso fake del proveedor.
//! En Windows el fixture es un `.cmd` que lanza Python con su ruta absoluta
//! (el PATH de Git Bash no vale dentro de cmd.exe); en Unix un script con shebang.
#![cfg(test)]

use std::path::PathBuf;

/// Localiza un intérprete Python lanzable desde `cmd.exe`.
#[cfg(windows)]
pub(crate) fn find_python() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for name in ["python.exe", "python3.exe"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Escribe `script` como fixture lanzable y devuelve (directorio, binario).
/// None cuando no hay intérprete Python disponible (el test se omite).
pub(crate) fn python_fixture(script: &str) -> Option<(tempfile::TempDir, PathBuf)> {
    let temp = tempfile::tempdir().ok()?;
    let py = temp.path().join("fixture.py");
    std::fs::write(&py, script).ok()?;
    #[cfg(windows)]
    let binary = {
        let python = find_python()?;
        let cmd = temp.path().join("fixture.cmd");
        std::fs::write(
            &cmd,
            format!(
                "@echo off\r\n\"{}\" \"%~dp0fixture.py\" %*\r\n",
                python.display()
            ),
        )
        .ok()?;
        cmd
    };
    #[cfg(unix)]
    let binary = {
        use std::os::unix::fs::PermissionsExt;
        let script_path = temp.path().join("fixture");
        std::fs::write(
            &script_path,
            format!("#!/bin/sh\nexec python3 \"{}\"\n", py.display()),
        )
        .ok()?;
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o700)).ok()?;
        script_path
    };
    Some((temp, binary))
}
