use super::{Location, Value};
use std::io;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::tweaks) struct Adapter {
    pub path: String,
    pub id: String,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::tweaks) struct Property {
    pub adapter: Adapter,
    pub keyword: &'static str,
    // Binary switches use 0/1. Checksum modes use two bits for transmit and receive.
    pub desired: u32,
}

impl Property {
    fn present(&self) -> io::Result<bool> {
        let id = Location::Registry(&self.adapter.path, "NetCfgInstanceId").read()?;
        Ok(matches!(id, Some(Value::Text(id)) if id.eq_ignore_ascii_case(&self.adapter.id)))
    }

    fn valid(&self, value: &Value) -> bool {
        match value {
            Value::Text(text) => {
                text.len() == 1 && text.parse::<u32>().is_ok_and(|v| v <= self.desired.max(1))
            }
            Value::Number(number) => *number <= self.desired.max(1),
            _ => false,
        }
    }

    pub fn read(&self) -> io::Result<Option<Value>> {
        // Windows can reuse a class subkey after a driver reinstall.
        if !self.present()? {
            return Ok(None);
        }
        match Location::Registry(&self.adapter.path, self.keyword).read() {
            Ok(value) => Ok(value.filter(|v| self.valid(v))),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(super) fn desired_value(&self, current: &Value) -> Value {
        if matches!(current, Value::Text(_)) {
            Value::Text(self.desired.to_string())
        } else {
            Value::Number(self.desired)
        }
    }

    // Segmentation offload can cost throughput on low-end adapters. Only
    // restore it automatically when the installed driver defaults to enabled.
    pub(super) fn recommended(&self) -> bool {
        let params = format!(r"{}\Ndi\Params\{}", self.adapter.path, self.keyword);
        match Location::Registry(&params, "Default").read() {
            Ok(Some(value)) => value == self.desired_value(&value),
            Ok(None) => self.keyword == "*RSS" || self.desired == 3,
            Err(_) => false,
        }
    }

    pub fn write(&self, value: &Value) -> io::Result<()> {
        let current = self
            .read()?
            .ok_or_else(|| io::Error::other("Network adapter changed. Refresh first."))?;
        if !self.valid(value) || std::mem::discriminant(value) != std::mem::discriminant(&current) {
            return Err(io::Error::other("Unsupported network adapter value."));
        }
        Location::Registry(&self.adapter.path, self.keyword).write(Some(value))
    }
}
