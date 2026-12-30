use crate::models::Profile;
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
use zeroize::Zeroizing;

fn protect(input: &[u8], encrypt: bool) -> Result<Zeroizing<Vec<u8>>> {
    let blob = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates the result with LocalAlloc. Never fall back to plaintext.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &blob,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &blob,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        ensure!(!out.pbData.is_null(), "Нет данных профиля.");
        let data = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let result = Zeroizing::new(data.to_vec());
        zeroize::Zeroize::zeroize(data);
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}
pub fn folder() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("APPDATA").context("Не найдена папка APPDATA.")?)
            .join("RunePort-Rust"),
    )
}
pub fn load(dir: &Path, port: u16) -> Result<Profile> {
    let data = match fs::read(dir.join("profile.dat")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let profile = Profile::new(port);
            save(dir, &profile)?;
            return Ok(profile);
        }
        Err(e) => return Err(e.into()),
    };
    let mut p: Profile = serde_json::from_slice(
        &protect(&data, false).context("Не удалось открыть профиль Windows.")?,
    )?;
    p.validate()?;
    Ok(p)
}
pub fn save(dir: &Path, p: &Profile) -> Result<()> {
    use std::io::Write;
    fs::create_dir_all(dir)?;
    let plain = Zeroizing::new(serde_json::to_vec(p)?);
    let data = protect(&plain, true)?;
    let path = dir.join("profile.dat.tmp");
    let mut file = fs::File::create(&path)?;
    file.write_all(&data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(path, dir.join("profile.dat")).context("Не удалось сохранить профиль RunePort.")
}

// Optional, explicit one-time migration. The old Electron runtime owns the
// safeStorage format. Only that runtime reads its own encrypted profile copy.
pub fn import_electron(electron: &Path, source: &Path, destination: &Path) -> Result<usize> {
    use std::process::Command;
    ensure!(
        electron.is_absolute() && electron.is_file(),
        "Укажите полный путь к electron.exe из исходного проекта."
    );
    let mut current = if destination.join("profile.dat").try_exists()? {
        Some(load(destination, 30000)?)
    } else {
        None
    };
    fs::create_dir_all(destination)?;
    let stage = std::path::absolute(destination)?.join(format!("import-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = (|| -> Result<Profile> {
        for file in ["Local State", "profile.dat"] {
            fs::copy(source.join(file), stage.join(file))
                .with_context(|| format!("В профиле RunePort не найден {file}."))?;
        }
        let helper = stage.join("read.cjs");
        fs::write(
            &helper,
            r#"
const {app,safeStorage}=require('electron');
const fs=require('node:fs');
app.setName('RunePort');
app.disableHardwareAcceleration();
app.whenReady().then(async()=>{
 const sealed=fs.readFileSync(require('node:path').join(app.getPath('userData'),'profile.dat'));
 const {result}=await safeStorage.decryptStringAsync(sealed);
 process.stdout.write(result,()=>app.exit(0));
}).catch(()=>app.exit(1));
"#,
        )?;
        let out = Command::new(electron)
            .arg(helper)
            .arg(format!("--user-data-dir={}", stage.display()))
            .env_remove("ELECTRON_RUN_AS_NODE")
            .env_remove("NODE_OPTIONS")
            .output()
            .context("Не удалось запустить Electron для импорта.")?;
        let bytes = Zeroizing::new(out.stdout);
        ensure!(
            out.status.success(),
            "Electron не смог открыть копию профиля RunePort."
        );
        let mut p: Profile =
            serde_json::from_slice(&bytes).context("Неизвестный формат старого профиля.")?;
        p.validate()?;
        Ok(p)
    })();
    // This directory is unique to this invocation and contains only migration scratch files.
    let _ = fs::remove_dir_all(&stage);
    let original = result?;
    let count = original.rooms.len();
    let (p, added) = if let Some(mut p) = current.take() {
        let before = p.rooms.len();
        for room in original.rooms {
            if !p
                .rooms
                .iter()
                .any(|r| r.id == room.id || r.invite == room.invite)
            {
                p.rooms.push(room);
            }
        }
        let added = p.rooms.len() - before;
        (p, added)
    } else {
        (original, count)
    };
    save(destination, &p)?;
    Ok(added)
}
