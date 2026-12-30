// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Announces the Mac with the tool of macOS, for a program that can't use its interface in C.

use std::ffi::OsStr;
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};

use nix::net::if_::if_indextoname;

use super::listen::{Announcement, SERVICE};

/// Runs `dns-sd` as long as something is announced. Also ends it if this program is killed: the
/// shell between them waits for the end of its input, which nobody else holds.
const UNTIL_THE_END: &str = r#""$@" & read -r _; kill "$!""#;

/// Announces entries with `/usr/bin/dns-sd`. It registers a host name of its own for each address,
/// so the name of the Mac isn't in them, and announces each address only in its own network.
#[derive(Default)]
pub struct DnsSd(Mutex<Vec<Child>>);

impl DnsSd {
    /// Replaces what was announced before.
    pub fn announce(&self, entries: &[Announcement]) {
        let mut running = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        end(&mut running);
        running.extend(entries.iter().filter_map(|entry| start(entry).ok()));
    }
}

impl Drop for DnsSd {
    fn drop(&mut self) {
        end(self.0.get_mut().unwrap_or_else(PoisonError::into_inner));
    }
}

/// The tool and what it needs to know.
fn command(entry: &Announcement) -> io::Result<[String; 10]> {
    // Without the interface, every network would get to know the addresses in the others.
    let interface = if_indextoname(entry.interface)?;
    let interface = interface.into_string().map_err(io::Error::other)?;
    // `nix` doesn't notice that there is no such interface any more.
    if interface.is_empty() {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok([
        "/usr/bin/dns-sd".into(),
        "-i".into(),
        interface,
        "-P".into(),
        entry.name.clone(),
        SERVICE.into(),
        "local".into(),
        entry.address.port().to_string(),
        format!("{}.local", entry.host),
        entry.address.ip().to_string(),
    ])
}

fn start(entry: &Announcement) -> io::Result<Child> {
    Command::new("/bin/sh")
        .args(["-c", UNTIL_THE_END, "sh"].map(OsStr::new))
        .args(command(entry)?)
        // So that Ctrl-C in the terminal doesn't end only the shell.
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

fn end(running: &mut Vec<Child>) {
    for child in &mut *running {
        drop(child.stdin.take());
    }
    for mut child in running.drain(..) {
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read};
    use std::net::{Ipv4Addr, SocketAddrV4};

    use super::*;

    /// Really announces something in the network of this Mac for a moment, so only by hand:
    /// `cargo test -p ferry-core --lib -- --ignored --nocapture announced_with_the_tool`
    #[test]
    #[ignore = "it announces something in the network"]
    fn announced_with_the_tool_of_macos() {
        let entry = Announcement {
            name: "0123456789abcdef".into(),
            host: "fedcba9876543210".into(),
            address: SocketAddrV4::new(Ipv4Addr::new(192, 168, 77, 5), 50_123),
            interface: 1,
        };
        let interface = if_indextoname(1).unwrap().into_string().unwrap();
        assert_eq!(command(&entry).unwrap()[1..3], ["-i".into(), interface]);
        let service = DnsSd::default();
        service.announce(std::slice::from_ref(&entry));
        let mut look = Command::new("/usr/bin/dns-sd")
            .args(["-L", &entry.name, SERVICE, "local"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(look.stdout.take().unwrap()).lines();
        let mut lines = lines.map(Result::unwrap);
        let found = lines.find(|line| line.contains("can be reached at"));
        look.kill().unwrap();
        look.wait().unwrap();
        let found = found.unwrap();
        println!("{found}");
        // Only on this interface, which doesn't leave the Mac.
        assert!(found.contains("(interface 1)"), "{found}");
        assert!(found.contains("fedcba9876543210.local.:50123"), "{found}");
    }

    #[test]
    fn each_address_is_announced_only_in_its_own_network() {
        let mut entry = Announcement {
            name: "a".into(),
            host: "b".into(),
            address: SocketAddrV4::new(Ipv4Addr::new(192, 168, 77, 5), 50_123),
            interface: 1,
        };
        let loopback = if_indextoname(1).unwrap().into_string().unwrap();
        let command_line = command(&entry).unwrap().join(" ");
        let expected = format!(
            "/usr/bin/dns-sd -i {loopback} -P a {SERVICE} local 50123 b.local 192.168.77.5"
        );
        assert_eq!(command_line, expected);
        // The network is gone. Announcing it everywhere would be wrong.
        entry.interface = 1_000_000;
        assert!(command(&entry).is_err());
    }

    /// Nothing may stay announced if this program is killed, which closes the pipe.
    #[test]
    fn the_tool_ends_when_its_input_does() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", UNTIL_THE_END, "sh", "/bin/sh", "-c"])
            .arg("echo started; exec sleep 100")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        assert_eq!(line, "started\n");
        drop(child.stdin.take());
        // The output only ends when nobody holds it any more, also not the tool.
        output.read_to_string(&mut line).unwrap();
        child.wait().unwrap();
    }
}
