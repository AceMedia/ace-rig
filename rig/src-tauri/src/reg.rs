//! The registry behind a trait, so what the Windows pages change can be tested on a copy.
//! Only the signed-in user's own part can be written: there is no way to ask for more.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Root {
    User,
    Machine,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Data {
    Num(u32),
    Text(String),
    Expand(String),
    Bytes(Vec<u8>),
    /// Something is there that is kept in another way or may not be read. Never written.
    #[serde(skip)]
    Other,
}

impl Data {
    pub fn num(&self) -> Option<u32> {
        match self {
            Data::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            Data::Text(s) | Data::Expand(s) => Some(s),
            _ => None,
        }
    }
}

pub trait Reg {
    fn get(&self, root: Root, key: &str, name: &str) -> Option<Data>;
    /// Every value of a key, by name. Empty when the key is missing.
    fn values(&self, root: Root, key: &str) -> Vec<(String, Data)>;
    /// Creates the key when it is missing.
    fn set(&self, key: &str, name: &str, data: &Data) -> Result<(), String>;
    fn remove(&self, key: &str, name: &str) -> Result<(), String>;
    /// Removes a key only if nothing is inside it.
    fn remove_empty_key(&self, key: &str) -> Result<(), String>;

    fn num(&self, root: Root, key: &str, name: &str) -> Option<u32> {
        self.get(root, key, name).and_then(|d| d.num())
    }
}

#[cfg(windows)]
pub struct Windows;

#[cfg(windows)]
mod os {
    use super::*;
    use std::io::{Error, ErrorKind};
    use winreg::enums::*;
    use winreg::types::FromRegValue;
    use winreg::{RegKey, RegValue};

    fn root_key(root: Root) -> RegKey {
        RegKey::predef(match root {
            Root::User => HKEY_CURRENT_USER,
            Root::Machine => HKEY_LOCAL_MACHINE,
        })
    }

    pub(super) fn data(v: &RegValue) -> Data {
        match v.vtype {
            REG_DWORD => u32::from_reg_value(v).map_or(Data::Other, Data::Num),
            REG_SZ => String::from_reg_value(v).map_or(Data::Other, Data::Text),
            REG_EXPAND_SZ => String::from_reg_value(v).map_or(Data::Other, Data::Expand),
            REG_BINARY => Data::Bytes(v.bytes.to_vec()),
            _ => Data::Other,
        }
    }

    fn explain(e: Error) -> String {
        if e.kind() == ErrorKind::PermissionDenied {
            "Windows does not let other programs change this setting.".into()
        } else {
            format!("Windows did not save the setting: {e}")
        }
    }

    fn missing_is_fine(r: std::io::Result<()>) -> Result<(), String> {
        match r {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(explain(e)),
            _ => Ok(()),
        }
    }

    impl Reg for Windows {
        fn get(&self, root: Root, key: &str, name: &str) -> Option<Data> {
            match root_key(root).open_subkey_with_flags(key, KEY_READ).and_then(|k| k.get_raw_value(name)) {
                Ok(v) => Some(data(&v)),
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                // There or not, it must not be taken for missing.
                Err(_) => Some(Data::Other),
            }
        }
        fn values(&self, root: Root, key: &str) -> Vec<(String, Data)> {
            let Ok(k) = root_key(root).open_subkey_with_flags(key, KEY_READ) else { return Vec::new() };
            k.enum_values().flatten().map(|(n, v)| (n, data(&v))).collect()
        }
        fn set(&self, key: &str, name: &str, d: &Data) -> Result<(), String> {
            if *d == Data::Other {
                return Err("That value cannot be written.".into());
            }
            let (k, _) = root_key(Root::User).create_subkey_with_flags(key, KEY_SET_VALUE).map_err(explain)?;
            match d {
                Data::Num(n) => k.set_value(name, n),
                Data::Text(s) => k.set_value(name, s),
                Data::Expand(s) => {
                    let bytes: Vec<u8> = s.encode_utf16().chain(Some(0)).flat_map(|c| c.to_le_bytes()).collect();
                    k.set_raw_value(name, &RegValue { bytes: bytes.into(), vtype: REG_EXPAND_SZ })
                }
                Data::Bytes(b) => k.set_raw_value(name, &RegValue { bytes: b.clone().into(), vtype: REG_BINARY }),
                Data::Other => Ok(()),
            }
            .map_err(explain)
        }
        fn remove(&self, key: &str, name: &str) -> Result<(), String> {
            missing_is_fine(root_key(Root::User).open_subkey_with_flags(key, KEY_SET_VALUE).and_then(|k| k.delete_value(name)))
        }
        fn remove_empty_key(&self, key: &str) -> Result<(), String> {
            let root = root_key(Root::User);
            let empty = match root.open_subkey_with_flags(key, KEY_READ) {
                Ok(k) => k.enum_values().next().is_none() && k.enum_keys().next().is_none(),
                Err(e) => return missing_is_fine(Err(e)),
            };
            if empty {
                missing_is_fine(root.delete_subkey(key))
            } else {
                Ok(())
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use winreg::enums::*;
    use winreg::RegValue;

    #[test]
    fn a_type_we_do_not_know_is_not_missing() {
        let of = |bytes: Vec<u8>, vtype| os::data(&RegValue { bytes: bytes.into(), vtype });
        assert_eq!(of(vec![1, 0, 0, 0], REG_DWORD), Data::Num(1));
        assert_eq!(of(vec![1; 8], REG_QWORD), Data::Other);
        assert_eq!(of(vec![0; 4], REG_MULTI_SZ), Data::Other);
        assert_eq!(of(vec![1], REG_DWORD), Data::Other);
        assert_eq!(Windows.get(Root::User, r"Software\Ace Rig has no such key", "x"), None);
    }
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// A registry in memory. Key and value names match whatever their case, as in Windows.
    #[derive(Default)]
    pub struct Fake {
        pub keys: RefCell<BTreeMap<(Root, String), BTreeMap<String, (String, Data)>>>,
        /// Refuses writes to a value of this name, as Windows does for protected settings.
        pub refuse: Option<&'static str>,
    }

    impl Fake {
        pub fn put(&self, root: Root, key: &str, name: &str, d: Data) {
            self.keys.borrow_mut().entry((root, key.to_lowercase())).or_default().insert(name.to_lowercase(), (name.into(), d));
        }
        pub fn has_key(&self, root: Root, key: &str) -> bool {
            let (exact, inside) = (key.to_lowercase(), format!("{}\\", key.to_lowercase()));
            self.keys.borrow().keys().any(|(r, k)| *r == root && (*k == exact || k.starts_with(&inside)))
        }
        pub fn all(&self) -> Vec<(Root, String, String, Data)> {
            self.keys.borrow().iter().flat_map(|((r, k), vs)| vs.values().map(move |(n, d)| (*r, k.clone(), n.clone(), d.clone()))).collect()
        }
    }

    impl Reg for Fake {
        fn get(&self, root: Root, key: &str, name: &str) -> Option<Data> {
            self.keys.borrow().get(&(root, key.to_lowercase()))?.get(&name.to_lowercase()).map(|v| v.1.clone())
        }
        fn values(&self, root: Root, key: &str) -> Vec<(String, Data)> {
            self.keys.borrow().get(&(root, key.to_lowercase())).map(|k| k.values().cloned().collect()).unwrap_or_default()
        }
        fn set(&self, key: &str, name: &str, d: &Data) -> Result<(), String> {
            if self.refuse.is_some_and(|r| r == name) {
                return Err("refused".into());
            }
            self.put(Root::User, key, name, d.clone());
            Ok(())
        }
        fn remove(&self, key: &str, name: &str) -> Result<(), String> {
            if let Some(k) = self.keys.borrow_mut().get_mut(&(Root::User, key.to_lowercase())) {
                k.remove(&name.to_lowercase());
            }
            Ok(())
        }
        fn remove_empty_key(&self, key: &str) -> Result<(), String> {
            let mut keys = self.keys.borrow_mut();
            let (id, inside) = ((Root::User, key.to_lowercase()), format!("{}\\", key.to_lowercase()));
            if keys.get(&id).is_some_and(|k| k.is_empty()) && !keys.keys().any(|(r, k)| *r == Root::User && k.starts_with(&inside)) {
                keys.remove(&id);
            }
            Ok(())
        }
    }
}
