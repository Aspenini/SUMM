//! Minimal reader for Qt `QSettings` INI files (as written by Eden's `qt-config.ini`).

use std::collections::HashMap;

/// Parsed INI: section name (URL-decoded, e.g. `Data Storage`) -> key -> value.
#[derive(Debug, Default)]
pub struct QtIni {
    sections: HashMap<String, HashMap<String, String>>,
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() && s.is_char_boundary(i + 3) {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1].replace("\\\\", "\\").replace("\\\"", "\"")
    } else {
        v.to_string()
    }
}

impl QtIni {
    pub fn parse(text: &str) -> Self {
        let mut ini = QtIni::default();
        let mut current = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                current = percent_decode(&line[1..line.len() - 1]);
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                ini.sections.entry(current.clone()).or_default().insert(k.trim().to_string(), unquote(v));
            }
        }
        ini
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.sections.get(section)?.get(key).map(String::as_str)
    }

    /// Eden stores `key\default=true` when the default is in use. Returns the configured
    /// value only when it overrides the default.
    pub fn get_override(&self, section: &str, key: &str) -> Option<&str> {
        let default = self.get(section, &format!("{key}\\default")).unwrap_or("true");
        if default == "false" {
            self.get(section, key).filter(|v| !v.is_empty())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_overridden_storage_paths() {
        let text = "[UI]\nfoo=1\n\n[Data%20Storage]\nsdmc_directory\\default=false\nsdmc_directory=C:/Users/x/AppData/Roaming/suyu/sdmc\nnand_directory\\default=true\nnand_directory=C:/ignored\n";
        let ini = QtIni::parse(text);
        assert_eq!(ini.get_override("Data Storage", "sdmc_directory"), Some("C:/Users/x/AppData/Roaming/suyu/sdmc"));
        assert_eq!(ini.get_override("Data Storage", "nand_directory"), None);
    }
}
