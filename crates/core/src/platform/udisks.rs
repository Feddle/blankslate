//! Unmounting through `UDisks2` (PRD §3.2, §5.2): the user's own session asks the service on the system bus, so no
//! root is needed and polkit decides. The only method called is `Filesystem.Unmount`, without options (no `force`).

use std::collections::HashMap;
use std::fmt::Write as _;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

use crate::error::{Error, Result};
use crate::model::Device;

const DESTINATION: &str = "org.freedesktop.UDisks2";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const BLOCK_DEVICES: &str = "/org/freedesktop/UDisks2/block_devices/";

/// `UDisks2` names a block device's object after its kernel name: ASCII letters and digits stay, every other byte
/// (including `_`) becomes `_` and two lowercase hex digits.
pub(super) fn block_object_path(kernel_name: &str) -> String {
    let mut path = String::from(BLOCK_DEVICES);
    for b in kernel_name.bytes() {
        if b.is_ascii_alphanumeric() {
            path.push(char::from(b));
        } else {
            let _ = write!(path, "_{b:02x}");
        }
    }
    path
}

/// What `Unmount` answered, in our terms.
fn map_error(e: &zbus::Error) -> Result<()> {
    if let zbus::Error::MethodError(name, detail, _) = e {
        match name.as_str() {
            "org.freedesktop.UDisks2.Error.NotAuthorized"
            | "org.freedesktop.UDisks2.Error.NotAuthorizedCanObtain"
            | "org.freedesktop.UDisks2.Error.NotAuthorizedDismissed" => return Err(Error::NotAuthorised),
            // Something else unmounted it first (a file manager): the goal is met.
            "org.freedesktop.UDisks2.Error.NotMounted" => return Ok(()),
            other => {
                let detail = detail.as_deref().unwrap_or("no detail");
                return Err(Error::Unmount(format!("{other}: {detail}")));
            }
        }
    }
    Err(Error::Unmount(e.to_string()))
}

/// Calls `Filesystem.Unmount` for each mounted partition of `device`, and for the device itself when a filesystem
/// sits on the whole disk, in order, and stops at the first refusal. Returns the mount points released. A failure
/// after some were released says which, so the caller does not report a half-done unmount as nothing done.
pub(super) fn unmount_over(conn: &Connection, device: &Device) -> Result<Vec<String>> {
    let targets = device
        .partitions
        .iter()
        .map(|p| (p.name.as_str(), &p.mount_points))
        .chain(std::iter::once((
            device.platform.kernel_name.as_str(),
            &device.mount_points,
        )))
        .filter(|(_, mounts)| !mounts.is_empty());
    let mut released = Vec::new();
    for (name, mount_points) in targets {
        match unmount_one(conn, name) {
            Ok(()) => released.extend(mount_points.iter().cloned()),
            Err(Error::Unmount(m)) if !released.is_empty() => {
                return Err(Error::Unmount(format!(
                    "{m} (already unmounted: {})",
                    released.join(", ")
                )));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(released)
}

fn unmount_one(conn: &Connection, kernel_name: &str) -> Result<()> {
    let path = block_object_path(kernel_name);
    let proxy =
        Proxy::new(conn, DESTINATION, path.as_str(), FILESYSTEM).map_err(|e| Error::Unmount(format!("{path}: {e}")))?;
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    match proxy.call::<_, _, ()>("Unmount", &options) {
        Ok(()) => Ok(()),
        Err(e) => map_error(&e),
    }
}

/// The D-Bus bus a connection is made on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bus {
    // Not used for UDisks2, which is a system service; kept so the choice is explicit and testable.
    #[allow(dead_code)]
    Session,
    System,
}

impl Bus {
    fn label(self) -> &'static str {
        match self {
            Bus::Session => "session",
            Bus::System => "system",
        }
    }
}

/// `UDisks2` is a system-bus service (the session bus has no `org.freedesktop.UDisks2`): the one place the bus is chosen.
const UNMOUNT_BUS: Bus = Bus::System;

fn connect(bus: Bus) -> Result<Connection> {
    match bus {
        Bus::Session => Connection::session(),
        Bus::System => Connection::system(),
    }
    .map_err(|e| Error::Unmount(format!("{} bus: {e}", bus.label())))
}

pub(super) fn unmount_on_system_bus(device: &Device) -> Result<Vec<String>> {
    // Nothing mounted: do not even connect, so a missing bus cannot fail a no-op.
    if device.mount_points.is_empty() && device.partitions.iter().all(|p| p.mount_points.is_empty()) {
        return Ok(Vec::new());
    }
    let conn = connect(UNMOUNT_BUS)?;
    unmount_over(&conn, device)
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::sync::{Arc, Mutex};

    use zbus::blocking::connection::Builder;
    use zbus::zvariant::OwnedValue;

    use super::*;
    use crate::model::{Fingerprint, Media, Partition, PlatformDetail, Transport};

    #[derive(zbus::DBusError, Debug)]
    #[zbus(prefix = "org.freedesktop.UDisks2.Error")]
    enum UdisksError {
        #[zbus(error)]
        ZBus(zbus::Error),
        NotAuthorized(String),
        NotAuthorizedDismissed(String),
        NotMounted(String),
        DeviceBusy(String),
    }

    /// Path and option count of each `Unmount` call.
    type Calls = Arc<Mutex<Vec<(String, usize)>>>;

    /// One `Filesystem` object: records its path on each call and answers as scripted.
    struct Fs {
        path: String,
        calls: Calls,
        answer: fn() -> std::result::Result<(), UdisksError>,
    }

    #[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
    impl Fs {
        #[allow(clippy::needless_pass_by_value)] // the D-Bus macro deserializes the argument by value
        fn unmount(&self, options: HashMap<String, OwnedValue>) -> std::result::Result<(), UdisksError> {
            self.calls.lock().unwrap().push((self.path.clone(), options.len()));
            (self.answer)()
        }
    }

    #[allow(deprecated)] // the async-io replacement needs a dependency we do not otherwise have
    /// A client connection to a server that exposes `Fs` at each path, over a socket pair (no bus daemon, no `UDisks2`).
    fn serve(paths: &[&'static str], answer: fn() -> std::result::Result<(), UdisksError>) -> (Connection, Calls) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (a, b) = UnixStream::pair().unwrap();
        let mut server = Builder::unix_stream(a).server(zbus::Guid::generate()).unwrap().p2p();
        for p in paths {
            let fs = Fs {
                path: (*p).to_string(),
                calls: calls.clone(),
                answer,
            };
            server = server.serve_at(p.to_string(), fs).unwrap();
        }
        // The handshake needs both ends at once.
        let handle = std::thread::spawn(move || server.build().unwrap());
        let client = Builder::unix_stream(b).p2p().build().unwrap();
        let server_conn = handle.join().unwrap();
        // Keep the server alive as long as the client by leaking it into the client's lifetime: tests are short.
        std::mem::forget(server_conn);
        (client, calls)
    }

    fn partition(name: &str, mounts: &[&str]) -> Partition {
        Partition {
            name: name.into(),
            fs_type: Some("vfat".into()),
            label: None,
            capacity_bytes: 1 << 30,
            mount_points: mounts.iter().map(|m| (*m).to_string()).collect(),
        }
    }

    fn device(partitions: Vec<Partition>) -> Device {
        Device {
            fingerprint: Fingerprint {
                transport: Transport::Usb { speed_mbps: None },
                bus_path: Some("usb-0:1".into()),
                vendor: None,
                model: None,
                serial: Some("S1".into()),
                capacity_bytes: 1 << 30,
                logical_sector: 512,
                physical_sector: 512,
                by_id: Some("usb-S1".into()),
                sysfs_path: "/sys/block/sdb".into(),
            },
            display_tag: "Stick".into(),
            media: Media::UsbStick,
            removable_hint: true,
            read_only: false,
            partitions,
            mount_points: Vec::new(),
            platform: PlatformDetail {
                kernel_name: "sdb".into(),
                major_minor: "8:16".into(),
            },
        }
    }

    #[test]
    fn object_path_keeps_alphanumerics_and_escapes_the_rest() {
        assert_eq!(block_object_path("sdb1"), "/org/freedesktop/UDisks2/block_devices/sdb1");
        assert_eq!(
            block_object_path("dm-0"),
            "/org/freedesktop/UDisks2/block_devices/dm_2d0"
        );
        assert_eq!(block_object_path("a_b"), "/org/freedesktop/UDisks2/block_devices/a_5fb");
    }

    #[test]
    fn calls_unmount_once_per_mounted_partition_and_nothing_else() {
        let (conn, calls) = serve(
            &[
                "/org/freedesktop/UDisks2/block_devices/sdb1",
                "/org/freedesktop/UDisks2/block_devices/sdb2",
                "/org/freedesktop/UDisks2/block_devices/sdb3",
            ],
            || Ok(()),
        );
        let d = device(vec![
            partition("sdb1", &["/media/a/ONE"]),
            partition("sdb2", &[]),
            partition("sdb3", &["/media/a/THREE", "/mnt/three"]),
        ]);
        let released = unmount_over(&conn, &d).unwrap();
        assert_eq!(released, ["/media/a/ONE", "/media/a/THREE", "/mnt/three"]);
        assert_eq!(
            *calls.lock().unwrap(),
            [
                ("/org/freedesktop/UDisks2/block_devices/sdb1".to_string(), 0),
                ("/org/freedesktop/UDisks2/block_devices/sdb3".to_string(), 0),
            ]
        );
    }

    #[test]
    fn nothing_mounted_calls_nothing() {
        let (conn, calls) = serve(&["/org/freedesktop/UDisks2/block_devices/sdb1"], || Ok(()));
        assert_eq!(
            unmount_over(&conn, &device(vec![partition("sdb1", &[])])).unwrap(),
            Vec::<String>::new()
        );
        assert!(calls.lock().unwrap().is_empty());
        assert_eq!(unmount_on_system_bus(&device(vec![])).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn unmount_talks_to_the_system_bus() {
        // UDisks2 is a system-bus service: on the session bus every real unmount fails (bs-yo63).
        assert_eq!(UNMOUNT_BUS, Bus::System);
        assert_eq!(UNMOUNT_BUS.label(), "system");
    }

    fn one_mounted() -> Device {
        device(vec![partition("sdb1", &["/media/a/ONE"])])
    }

    const SDB1: &str = "/org/freedesktop/UDisks2/block_devices/sdb1";

    #[test]
    fn polkit_refusals_are_not_authorised() {
        let (conn, _) = serve(&[SDB1], || Err(UdisksError::NotAuthorized("no".into())));
        assert_eq!(unmount_over(&conn, &one_mounted()), Err(Error::NotAuthorised));
        let (conn, _) = serve(&[SDB1], || Err(UdisksError::NotAuthorizedDismissed("no".into())));
        assert_eq!(unmount_over(&conn, &one_mounted()), Err(Error::NotAuthorised));
    }

    #[test]
    fn already_unmounted_counts_as_unmounted() {
        let (conn, _) = serve(&[SDB1], || Err(UdisksError::NotMounted("gone".into())));
        assert_eq!(unmount_over(&conn, &one_mounted()).unwrap(), ["/media/a/ONE"]);
    }

    #[test]
    fn other_failures_are_unmount_errors_and_stop_the_loop() {
        let (conn, calls) = serve(&[SDB1, "/org/freedesktop/UDisks2/block_devices/sdb2"], || {
            Err(UdisksError::DeviceBusy("target is busy".into()))
        });
        let d = device(vec![partition("sdb1", &["/a"]), partition("sdb2", &["/b"])]);
        let Err(Error::Unmount(m)) = unmount_over(&conn, &d) else {
            panic!("expected an unmount error")
        };
        assert!(m.contains("DeviceBusy") && m.contains("target is busy"), "{m}");
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_filesystem_on_the_whole_disk_is_unmounted_through_the_disks_own_object() {
        let (conn, calls) = serve(&["/org/freedesktop/UDisks2/block_devices/sdb"], || Ok(()));
        let mut d = device(vec![]);
        d.mount_points = vec!["/media/a/WHOLE".into()];
        assert_eq!(unmount_over(&conn, &d).unwrap(), ["/media/a/WHOLE"]);
        assert_eq!(
            *calls.lock().unwrap(),
            [("/org/freedesktop/UDisks2/block_devices/sdb".to_string(), 0)]
        );
    }

    #[test]
    fn a_later_failure_names_what_was_already_unmounted() {
        // Only sdb1 exists on the fake bus: sdb2 fails as a missing object.
        let (conn, _) = serve(&[SDB1], || Ok(()));
        let d = device(vec![partition("sdb1", &["/a"]), partition("sdb2", &["/b"])]);
        let Err(Error::Unmount(m)) = unmount_over(&conn, &d) else {
            panic!("expected an unmount error")
        };
        assert!(m.contains("already unmounted: /a"), "{m}");
    }

    #[test]
    fn a_missing_object_is_an_unmount_error() {
        let (conn, _) = serve(&["/org/freedesktop/UDisks2/block_devices/other"], || Ok(()));
        assert!(matches!(unmount_over(&conn, &one_mounted()), Err(Error::Unmount(_))));
    }
}
