//! Access and report APIs on a disposable tmux daemon.

use rstmux::access::AccessOptions;
use rstmux::error::Error;
use rstmux::reports::MessagesOptions;
use rstmux::testing::TmuxTestServer;
use std::process::Command;
use std::str::from_utf8;

#[test]
fn access_group_can_be_granted_and_revoked() {
    let fixture = TmuxTestServer::new().unwrap();
    let server = fixture.server();
    let group = Command::new("id").arg("-gn").output().unwrap();
    assert!(group.status.success());
    let group = from_utf8(&group.stdout).unwrap().trim_end_matches('\n');

    server
        .grant_access(
            group,
            AccessOptions {
                is_group: true,
                read_only: true,
            },
        )
        .unwrap();
    assert!(
        server
            .access_list()
            .unwrap()
            .iter()
            .any(|entry| return entry.name == group && entry.is_group && entry.read_only)
    );
    server
        .grant_access(
            group,
            AccessOptions {
                is_group: true,
                read_only: false,
            },
        )
        .unwrap();
    assert!(
        server
            .access_list()
            .unwrap()
            .iter()
            .any(|entry| return entry.name == group && entry.is_group && !entry.read_only)
    );
    server.revoke_access(group, true).unwrap();
    assert!(
        !server
            .access_list()
            .unwrap()
            .iter()
            .any(|entry| return entry.name == group && entry.is_group)
    );
}

#[test]
fn access_and_history_reject_invalid_names() {
    let fixture = TmuxTestServer::new().unwrap();
    let server = fixture.server();
    for name in ["", "bad\0name"] {
        assert!(matches!(
            server.grant_access(name, AccessOptions::default()),
            Err(Error::InvalidArgument(_))
        ));
        assert!(matches!(
            server.revoke_access(name, false),
            Err(Error::InvalidArgument(_))
        ));
    }

    assert!(matches!(
        server.prompt_history(Some("bad\0type")),
        Err(Error::InvalidArgument(_))
    ));
    assert!(matches!(
        server.clear_prompt_history(Some("bad\0type")),
        Err(Error::InvalidArgument(_))
    ));
    server.clear_prompt_history(None).unwrap();
    assert_eq!(server.prompt_history(None).unwrap(), Vec::<String>::new());
    server.messages(MessagesOptions::default()).unwrap();
}
