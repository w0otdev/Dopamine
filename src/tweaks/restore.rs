use super::system::Target;
use super::windows::{Location, Value};
use std::io;

const USER: &str = r"HKCU\Software\Dopamine\TweakPC\Restore";
const MACHINE: &str = r"HKLM\Software\Dopamine\TweakPC\Restore";

fn invalid() -> io::Error {
    io::Error::other("Invalid restore record.")
}

fn format_decimal_u128(mut n: u128, buf: &mut [u8; 39]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap()
}

impl Value {
    pub(super) fn display(&self) -> String {
        match self {
            Self::Absent => "unset".into(),
            Self::Text(s) if s.is_empty() => "empty string".into(),
            Self::Text(s) => s.clone(),
            Self::Number(n) => n.to_string(),
            Self::Wide(n) => n.to_string(),
            Self::Plan(id) => format!("{id:032x}"),
        }
    }

    // Length-prefixed UTF-8 keeps arbitrary registry text (including newlines)
    // and the distinction between an empty string and an absent value.
    fn append(&self, output: &mut String) {
        use std::fmt::Write;
        let mut tmp = [0u8; 39];
        match self {
            Self::Absent => output.push_str("-0:"),
            Self::Text(s) => {
                let _ = write!(output, "s{}:{s}", s.len());
            }
            Self::Number(n) => {
                let s = format_decimal_u128(*n as u128, &mut tmp);
                let _ = write!(output, "d{}:{s}", s.len());
            }
            Self::Wide(n) => {
                let s = format_decimal_u128(*n as u128, &mut tmp);
                let _ = write!(output, "q{}:{s}", s.len());
            }
            Self::Plan(id) => {
                let s = format_decimal_u128(*id, &mut tmp);
                let _ = write!(output, "p{}:{s}", s.len());
            }
        }
    }

    fn take(input: &mut &str) -> io::Result<Self> {
        let (header, rest) = input.split_once(':').ok_or_else(invalid)?;
        let (kind, length) = header.split_at_checked(1).ok_or_else(invalid)?;
        let length = length.parse::<usize>().map_err(|_| invalid())?;
        let (data, tail) = rest.split_at_checked(length).ok_or_else(invalid)?;
        *input = tail;
        match kind {
            "-" if data.is_empty() => Ok(Self::Absent),
            "s" => Ok(Self::Text(data.into())),
            "d" => data.parse().map(Self::Number).map_err(|_| invalid()),
            "q" => data.parse().map(Self::Wide).map_err(|_| invalid()),
            "p" => data.parse().map(Self::Plan).map_err(|_| invalid()),
            _ => Err(invalid()),
        }
    }
}

#[derive(Clone)]
pub(super) struct Backup {
    pub original: Value,
    pub record: Value,
    pub legacy: Option<(&'static str, String)>,
}

impl Backup {
    fn name(target: &Target) -> String {
        match target {
            // A new adapter can inherit the same numbered class subkey.
            Target::Adapter(property) => format!(
                r"Network adapter {}\{}",
                property.adapter.id, property.keyword
            ),
            _ => target.label(),
        }
    }

    pub fn read(target: &Target, current: &Value) -> io::Result<Option<Self>> {
        let name = Self::name(target);
        let path = if target.admin() { MACHINE } else { USER };
        let mut legacy = None;
        let record = match Location::Registry(path, &name).read()? {
            Some(record) => record,
            None => {
                // Older releases saved these two REG_SZ switches by class path.
                let Target::Adapter(property) = target else {
                    return Ok(None);
                };
                if !matches!(property.keyword, "*RSS" | "*InterruptModeration")
                    || !matches!(current, Value::Text(_))
                {
                    return Ok(None);
                }
                let old_name = target.label();
                let Some(record) = Location::Registry(path, &old_name).read()? else {
                    return Ok(None);
                };
                legacy = Some((path, old_name));
                record
            }
        };
        let Value::Text(text) = &record else {
            return Err(invalid());
        };
        let mut data = text.as_str();
        let original = Value::take(&mut data)?;
        let last = Value::take(&mut data)?;
        let matches = if data.is_empty() {
            last == *current
        } else {
            let pending = Value::take(&mut data)?;
            pending == *current || last == *current
        };
        if !data.is_empty() {
            return Err(invalid());
        }
        Ok((matches && original != *current).then_some(Self {
            original,
            record,
            legacy,
        }))
    }
}

pub(super) struct Edit {
    pub target: Target,
    pub desired: Value,
    current: Value,
    original: Value,
    path: &'static str,
    name: String,
    previous: Option<Value>,
    legacy: bool,
}

impl Edit {
    pub fn new(target: Target, current: Value, desired: Value, backup: Option<Backup>) -> Self {
        let path = if target.admin() { MACHINE } else { USER };
        let name = Backup::name(&target);
        let original = backup
            .as_ref()
            .map_or_else(|| current.clone(), |b| b.original.clone());
        let legacy = backup.as_ref().and_then(|b| b.legacy.clone());
        let (path, name) = legacy.clone().unwrap_or((path, name));
        let previous = backup.map(|b| b.record);
        Self {
            target,
            desired,
            current,
            original,
            path,
            name,
            previous,
            legacy: legacy.is_some(),
        }
    }

    fn save(&self, value: Option<&Value>) -> io::Result<()> {
        let location = Location::Registry(self.path, &self.name);
        location.write(value)?;
        if location.read()?.as_ref() != value {
            return Err(io::Error::other("Could not verify backup."));
        }
        Ok(())
    }

    fn record(&self, pending: bool) -> Value {
        let mut record = String::new();
        self.original.append(&mut record);
        if pending {
            self.current.append(&mut record);
        }
        self.desired.append(&mut record);
        Value::Text(record)
    }

    pub fn commit(&self) -> io::Result<()> {
        let saved = if self.legacy {
            Location::Registry(self.path, &self.name).read()?
        } else {
            Backup::read(&self.target, &self.current)?.map(|b| b.record)
        };
        if saved != self.previous || self.target.read(None)?.as_ref() != Some(&self.current) {
            return Err(io::Error::other(
                "Changed outside Dopamine. Refresh before applying.",
            ));
        }
        // Leave a readable record on both sides of a write until verified.
        if !self.legacy {
            self.save(Some(&self.record(true)))?;
        }
        let result = self.target.write(&self.desired).and_then(|()| {
            if self.desired == self.original {
                self.save(None)
            } else {
                self.save(Some(&self.record(false)))
            }
        });
        if let Err(error) = result {
            if let Err(rollback) = self.rollback() {
                return Err(io::Error::other(format!(
                    "{error}. Rollback incomplete: {rollback}"
                )));
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn rollback(&self) -> io::Result<()> {
        let actual = self.target.read(None)?;
        if actual.as_ref() == Some(&self.desired) {
            self.target.write(&self.current)?;
        } else if actual.as_ref() != Some(&self.current) {
            return Err(io::Error::other("Setting changed during rollback."));
        }
        self.save(self.previous.as_ref())
    }
}
