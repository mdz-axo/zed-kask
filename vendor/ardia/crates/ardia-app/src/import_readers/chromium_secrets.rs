#[cfg(not(windows))]
use std::path::Path;

pub use ardia_import_readers::chromium_secrets::*;
#[cfg(target_os = "macos")]
use zeroize::Zeroizing;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeychainItem {
    pub service: String,
    pub account: String,
}

pub fn keychain_items(browser: &str) -> Vec<KeychainItem> {
    crate::import::definition(browser)
        .map(|definition| definition.keychain_items())
        .unwrap_or_default()
        .into_iter()
        .map(|(service, account)| KeychainItem { service, account })
        .collect()
}

pub fn keychain_service(browser: &str) -> Option<String> {
    keychain_items(browser)
        .first()
        .map(|item| item.service.clone())
}

#[cfg(target_os = "macos")]
pub fn keychain_secret(items: &[KeychainItem]) -> Result<Zeroizing<Vec<u8>>, String> {
    use security_framework::passwords::get_generic_password;
    let mut last = None;
    for item in items {
        match get_generic_password(&item.service, &item.account) {
            Ok(secret) if !secret.is_empty() => return Ok(Zeroizing::new(secret)),
            Ok(_) => return Err(format!("{} is empty", item.service)),
            Err(error) if error.code() == -25300 => {
                last = Some(format!("No {} item in the Keychain", item.service))
            }
            Err(error) if matches!(error.code(), -128 | -25293 | -25308) => {
                return Err(format!("Access to {} was denied", item.service));
            }
            Err(error) => {
                return Err(format!(
                    "Keychain error {} reading {}",
                    error.code(),
                    item.service
                ));
            }
        }
    }
    Err(last.unwrap_or_else(|| "This browser has no Keychain item".into()))
}

#[cfg(target_os = "linux")]
pub fn unlock(browser: &str, _user_data: Option<&Path>) -> Result<Key, String> {
    use crate::os_secrets::secret_service::{Failure, chromium};
    let storage = chromium::safe_storage(browser).ok_or("This browser has no Safe Storage key")?;
    match chromium::keyring_secret(storage) {
        Ok(found) => Ok(keyring_key(found.as_deref().map(Vec::as_slice))),
        Err(Failure::Locked) => Err("The system keyring is locked".into()),
        Err(Failure::NoService(_)) => Ok(keyring_key(None)),
        Err(other) => Err(format!(
            "The system keyring didn't allow access to {}'s Safe Storage key: {}",
            storage.product,
            other.message()
        )),
    }
}

#[cfg(target_os = "macos")]
pub fn unlock(browser: &str, _user_data: Option<&Path>) -> Result<Key, String> {
    keychain_secret(&keychain_items(browser)).map(|secret| derive_key(&secret))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn unlock(_browser: &str, _user_data: Option<&Path>) -> Result<Key, String> {
    Err("Encrypted data can't be unlocked here".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browsers_name_their_keychain_items() {
        assert_eq!(
            keychain_service("chrome").as_deref(),
            Some("Chrome Safe Storage")
        );
        assert_eq!(keychain_service("arc").as_deref(), Some("Arc Safe Storage"));
        assert_eq!(keychain_service("safari"), None);
    }
}
