// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Looks at what macOS says about the phone. Nothing here opens, changes or stops
//! anything: it runs Apple's `ioreg` and `ps` and reads what they print.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::phone::Identity;

/// What macOS says about the phone at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsbView {
    /// Whether it is plugged in. `None` if macOS doesn't say.
    pub listed: Option<bool>,
    /// The program that holds the part of the phone that Freight Commander needs.
    pub holder: Option<Holder>,
    /// The program that holds the phone as a whole, such as `adb`. That doesn't have to
    /// be in the way of Freight Commander.
    pub holds_device: Option<Holder>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    /// Its name, for the screen only. The name of an unknown program could tell
    /// something about the person.
    pub name: String,
    /// The name for the report.
    pub public: String,
}

/// Programs known to use phones. Anything else gets a name in the report only if it
/// belongs to macOS.
const KNOWN: [&str; 16] = [
    "adb",
    "Android File Transfer",
    "Android File Transfer Agent",
    "Google Chrome",
    "Image Capture",
    "MacDroid",
    "OpenMTP",
    "Photos",
    "Preview",
    "ptpcamerad",
    "mscamerad-xpc",
    "freight",
    "Freight Commander",
    // Their names until 1.0.0.
    "ferry",
    "Ferry",
    "ferry-hardware-kit",
];

impl Holder {
    /// `path` is where the program is, if that is known.
    fn new(name: &str, path: Option<&str>) -> Self {
        let is_apples = path.is_some_and(|path| {
            ["/System/", "/usr/libexec/", "/usr/sbin/"]
                .iter()
                .any(|start| path.starts_with(start))
        });
        // macOS cuts long names off.
        let known = KNOWN
            .iter()
            .find(|known| **known == name || (name.len() >= 15 && known.starts_with(name)));
        let public = match known {
            Some(known) => (*known).to_owned(),
            None if is_apples => format!("{name} (part of macOS)"),
            None => "another program (its name is only shown on the screen)".into(),
        };
        Self {
            name: name.into(),
            public,
        }
    }
}

/// Runs a program that only prints something. `None` if it can't.
pub fn output(program: impl AsRef<OsStr>, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status.success() && !text.trim().is_empty()).then_some(text)
}

pub fn look(phone: &Identity) -> UsbView {
    if !Path::new("/usr/sbin/ioreg").exists() {
        return UsbView::default();
    }
    let print = output(
        "/usr/sbin/ioreg",
        &["-r", "-c", "IOUSBHostDevice", "-l", "-w", "0"],
    );
    // It prints nothing if no USB device is connected, but also if it isn't allowed to
    // look. The registry itself is never empty.
    if print.is_none() && output("/usr/sbin/ioreg", &["-d", "1", "-w", "0"]).is_none() {
        return UsbView::default();
    }
    read(&print.unwrap_or_default(), phone, |id| {
        let path = output("/bin/ps", &["-p", id, "-o", "comm="])?;
        Some(path.trim().to_owned())
    })
}

/// One entry of the registry.
struct Node<'a> {
    depth: usize,
    line: &'a str,
    properties: Vec<(&'a str, &'a str)>,
}

impl Node<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        let (_, value) = self.properties.iter().find(|(name, _)| *name == key)?;
        Some(value.trim_matches('"'))
    }

    fn has_class(&self, class: &str) -> bool {
        self.line.contains(&format!("<class {class},"))
    }

    /// Who holds this. A part of macOS itself has no process number.
    fn owner(&self, path: impl Fn(&str) -> Option<String>) -> Option<Holder> {
        let owner = self.get("UsbExclusiveOwner")?;
        let Some((id, name)) = owner.strip_prefix("pid ").and_then(|o| o.split_once(", ")) else {
            return Some(Holder {
                name: owner.into(),
                public: "a driver of macOS".into(),
            });
        };
        let path = id.parse::<u32>().ok().and_then(|_| path(id));
        Some(Holder::new(name, path.as_deref()))
    }
}

/// Reads what `ioreg` printed. `path` finds a program by its process number.
///
/// Not verified on hardware: that every phone shows its part for files with USB class 6
/// or a name with "MTP". Otherwise the holder isn't found, and the report says so.
fn read(print: &str, phone: &Identity, path: impl Fn(&str) -> Option<String>) -> UsbView {
    let mut nodes: Vec<Node> = Vec::new();
    for line in print.lines() {
        if let Some(depth) = line.find("+-o ") {
            nodes.push(Node {
                depth,
                line,
                properties: Vec::new(),
            });
        } else if let (Some((key, value)), Some(node)) = (
            line.trim_start_matches([' ', '|'])
                .strip_prefix('"')
                .and_then(|line| line.split_once("\" = ")),
            nodes.last_mut(),
        ) {
            node.properties.push((key, value));
        }
    }
    let is_phone = |node: &Node| {
        let has = |key, value: &str| node.get(key) == Some(value);
        node.has_class("IOUSBHostDevice")
            && has("idVendor", &phone.vendor.to_string())
            && match &phone.serial {
                Some(serial) => has("USB Serial Number", serial),
                None => has("USB Product Name", &phone.name),
            }
    };
    let Some(at) = nodes.iter().position(is_phone) else {
        return UsbView {
            listed: Some(false),
            ..UsbView::default()
        };
    };
    let device = &nodes[at];
    let is_for_files = |node: &&Node| {
        node.has_class("IOUSBHostInterface")
            && (node.get("bInterfaceClass") == Some("6")
                || node
                    .get("kUSBString")
                    .is_some_and(|name| name.contains("MTP")))
    };
    let holder = nodes[at + 1..]
        .iter()
        .take_while(|node| node.depth > device.depth)
        .filter(is_for_files)
        .find_map(|node| node.owner(&path));
    UsbView {
        listed: Some(true),
        holder,
        holds_device: device.owner(&path),
    }
}

/// Whether an app is open. `None` if macOS doesn't say.
pub fn is_open(app: &str) -> Option<bool> {
    let programs = output("/bin/ps", &["-axo", "comm="])?;
    // In the sandbox, `ps` could show only some of the programs.
    programs.contains("/sbin/launchd").then(|| {
        let program = format!("/{app}.app/Contents/MacOS/{app}");
        programs.lines().any(|line| line.ends_with(&program))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As macOS 26 prints it, with made-up numbers and most lines left out.
    const PRINT: &str = r#"+-o Keyboard@00200000  <class IOUSBHostDevice, id 0x1, registered, matched, active, busy 0>
  | {
  |   "idVendor" = 1452
  |   "UsbExclusiveOwner" = "pid 7, other"
  | }
+-o EXAMPLE_Android@00100000  <class IOUSBHostDevice, id 0x2, registered, matched, active, busy 0>
  | {
  |   "USB Serial Number" = "TESTSERIAL1"
  |   "USB Product Name" = "EXAMPLE_Android"
  |   "idVendor" = 1256
  |   "UsbExclusiveOwner" = "pid 77463, adb"
  | }
  +-o AppleUSBCDCCompositeDevice  <class AppleUSBCDCCompositeDevice, id 0x3, !registered>
  +-o CDC Abstract Control Model (ACM)@1  <class IOUSBHostInterface, id 0x4, registered>
  | | {
  | |   "bInterfaceClass" = 2
  | |   "UsbExclusiveOwner" = "AppleUSBACMControl"
  | | }
  +-o MTP@0  <class IOUSBHostInterface, id 0x5, registered, matched, active>
  | | {
  | |   "USB Serial Number" = "TESTSERIAL1"
  | |   "bInterfaceClass" = 6
  | |   "kUSBString" = "MTP"
  | |   "UsbExclusiveOwner" = "pid 52603, ptpcamerad"
  | | }
"#;

    fn phone(serial: &str) -> Identity {
        Identity::for_tests(1256, Some(serial), "EXAMPLE_Android")
    }

    #[test]
    fn the_holder_of_the_file_part_is_told_apart_from_the_rest() {
        let path = |id: &str| (id == "52603").then(|| "/usr/libexec/ptpcamerad".to_owned());
        let view = read(PRINT, &phone("TESTSERIAL1"), path);
        assert_eq!(view.listed, Some(true));
        assert_eq!(view.holder.unwrap().public, "ptpcamerad");
        assert_eq!(view.holds_device.unwrap().public, "adb");
    }

    #[test]
    fn a_phone_that_nothing_uses_has_no_holder() {
        let print = PRINT.replace("UsbExclusiveOwner", "SomethingElse");
        let view = read(&print, &phone("TESTSERIAL1"), |_| None);
        assert_eq!((view.holder, view.holds_device), (None, None));
    }

    #[test]
    fn another_phone_is_not_taken_for_this_one() {
        let view = read(PRINT, &phone("TESTSERIAL2"), |_| None);
        assert_eq!(view.listed, Some(false));
        assert_eq!(view.holder, None);
        assert_eq!(
            read("", &phone("TESTSERIAL1"), |_| None).listed,
            Some(false)
        );
    }

    #[test]
    fn a_program_that_could_be_private_is_not_named_in_the_report() {
        let holder = |name, path| Holder::new(name, path).public;
        assert!(!holder("annas-tool", Some("/Users/anna/annas-tool")).contains("anna"));
        assert!(!holder("annas-tool", None).contains("anna"));
        assert_eq!(
            holder("newcamerad", Some("/usr/libexec/newcamerad")),
            "newcamerad (part of macOS)"
        );
        assert_eq!(holder("Android File Tra", None), "Android File Transfer");
    }
}
