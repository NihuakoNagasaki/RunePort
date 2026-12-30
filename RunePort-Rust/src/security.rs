use crate::models::*;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh::{EndpointId, SecretKey};
use rand::{RngCore, rngs::OsRng};
use std::sync::LazyLock;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub fn clean_name(s: &str) -> Result<String> {
    static CONTROL: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[\p{Cc}\p{Cf}]").unwrap());
    let s = CONTROL.replace_all(s.trim(), "");
    ensure!(
        !s.trim().is_empty() && s.encode_utf16().count() <= 48,
        "Введите имя длиной до 48 символов."
    );
    Ok(s.into_owned())
}
pub fn decode<const N: usize>(s: &str) -> Result<[u8; N]> {
    B64.decode(s)?
        .try_into()
        .ok()
        .context("Неверная длина ключа.")
}
pub fn token() -> [u8; 24] {
    let mut bytes = [0; 24];
    OsRng.fill_bytes(&mut bytes);
    bytes
}
pub fn encode(bytes: impl AsRef<[u8]>) -> String {
    B64.encode(bytes)
}
pub fn matches(value: &str, expected: &[u8; 24]) -> bool {
    value.len() == 32 && decode::<24>(value).is_ok_and(|x| bool::from(x.ct_eq(expected)))
}
pub fn identity() -> (String, String) {
    let k = SecretKey::generate();
    let mut ticket = k.public().as_bytes().to_vec();
    ticket.extend(token());
    (format!("RP1-{}", encode(ticket)), encode(k.to_bytes()))
}
pub fn parse_invite(raw: &str) -> Result<(EndpointId, [u8; 24])> {
    let s = raw.trim();
    ensure!(
        raw.len() < 256 && s.len() == 79 && s.starts_with("RP1-"),
        "Вставьте полный ключ RunePort, начиная с RP1-."
    );
    let data = decode::<56>(&s[4..]).context("Ключ повреждён.")?;
    Ok((
        EndpointId::from_bytes(data[..32].try_into()?)?,
        data[32..].try_into()?,
    ))
}
pub fn password_len(s: &str) -> Result<()> {
    ensure!(
        s.encode_utf16().count() <= 128,
        "Допустим пароль длиной до 128 символов."
    );
    Ok(())
}
fn derive(password: &str, salt: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0; 32]);
    scrypt::scrypt(
        password.as_bytes(),
        salt,
        &scrypt::Params::new(17, 8, 1, 32).unwrap(),
        &mut *out,
    )
    .unwrap();
    out
}
pub fn verify(password: &str, v: &Verifier) -> Result<bool> {
    password_len(password)?;
    let actual = derive(password, &decode::<16>(&v.salt)?);
    Ok(bool::from(actual.ct_eq(&decode::<32>(&v.digest)?)))
}
pub fn make_room(mut info: Info, old: Option<Room>, password: &str, clear: bool) -> Result<Room> {
    info.validate()?;
    password_len(password)?;
    let mut room = if let Some(r) = old {
        ensure!(r.own(), "Это гостевое лобби.");
        r
    } else {
        let (invite, key) = identity();
        Room {
            id: uuid::Uuid::new_v4().to_string(),
            info: info.clone(),
            invite,
            private_key: Some(key),
            verifier: None,
        }
    };
    if clear {
        room.verifier = None;
    }
    if !password.is_empty() {
        ensure!(
            password.trim().encode_utf16().count() >= 6,
            "Используйте пароль длиной от 6 символов."
        );
        let mut salt = [0; 16];
        OsRng.fill_bytes(&mut salt);
        room.verifier = Some(Verifier {
            salt: encode(salt),
            digest: encode(*derive(password, &salt)),
        });
    }
    info.locked = room.verifier.is_some();
    room.info = info;
    room.validate()?;
    Ok(room)
}
