//! The destination guard (`src/guard.rs`) is the only code in this crate that resolves host names
//! or opens sockets, so nothing can reach an address the guard did not check.

use std::path::Path;

/// Calls that resolve names or open sockets.
const NEEDLES: &[&str] = &[
    "TcpStream::connect",
    "TcpSocket",
    "UdpSocket",
    "lookup_host",
    "to_socket_addrs",
    "std::net::TcpStream",
];

#[test]
fn only_the_guard_resolves_or_connects() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut checked = 0;
    let mut guard_has_them = false;
    for entry in std::fs::read_dir(&src).expect("src/") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("source");
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name == "guard.rs" {
            guard_has_them = text.contains("TcpStream::connect") && text.contains("lookup_host");
            continue;
        }
        for needle in NEEDLES {
            assert!(
                !text.contains(needle),
                "{name} uses {needle}; only src/guard.rs may resolve or connect"
            );
        }
        checked += 1;
    }
    assert!(checked >= 8, "found only {checked} other source files");
    assert!(
        guard_has_them,
        "the guard should be where connections are made"
    );
}
