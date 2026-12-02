// Ported from the Tinycast fork, Tests/nc-DictationSharing-bind-test.swift,
// commit fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use super::*;

#[test]
fn accepts_ipv4_loopback_and_replies_to_a_half_closed_upload() {
    let listener = bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let address = listener.local_addr().unwrap();
    assert_eq!(address.ip(), Ipv4Addr::LOCALHOST);
    assert!(TcpStream::connect((std::net::Ipv6Addr::LOCALHOST, address.port())).is_err());

    let mut client = TcpStream::connect(address).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    // Bound the underlying socket calls in case the TCP half-close contract fails.
    client.set_read_timeout(Some(REPLY_DEADLINE)).unwrap();
    server.set_read_timeout(Some(REPLY_DEADLINE)).unwrap();
    client.write_all(b"request").unwrap();
    client.shutdown(Shutdown::Write).unwrap();

    let mut request = Vec::new();
    server.read_to_end(&mut request).unwrap();
    assert_eq!(request, b"request");

    let (finish, watch) = UnixStream::pair().unwrap();
    thread::scope(|scope| {
        let (result, state) = mpsc::channel();
        let socket = server.as_raw_fd();
        scope.spawn(move || {
            result.send(disconnected(socket, &watch)).unwrap();
        });

        server.write_all(b"reply").unwrap();
        let mut reply = [0; 5];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"reply");

        drop(finish);
        assert!(!state.recv_timeout(REPLY_DEADLINE).unwrap());
    });
}

#[test]
fn detects_reset_even_after_the_client_finishes_sending() {
    let listener = bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    server.set_read_timeout(Some(REPLY_DEADLINE)).unwrap();
    socket2::SockRef::from(&client)
        .set_linger(Some(Duration::ZERO))
        .unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    assert_eq!(server.read(&mut [0; 1]).unwrap(), 0);

    let (finish, watch) = UnixStream::pair().unwrap();
    thread::scope(|scope| {
        let (result, state) = mpsc::channel();
        let socket = server.as_raw_fd();
        scope.spawn(move || {
            result.send(disconnected(socket, &watch)).unwrap();
        });

        drop(client);
        // Bound the test of the kernel notification. Closing finish also frees the watcher.
        let reset = state.recv_timeout(REPLY_DEADLINE);
        drop(finish);
        assert_eq!(reset, Ok(true));
    });
}

#[test]
fn a_spent_deadline_times_out_without_reading() {
    let listener = bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    client.write_all(b"x").unwrap();
    let deadline = Cell::new(Duration::ZERO);
    let mut reader = DeadlineReader {
        stream: &server,
        accepted: Instant::now(),
        deadline: &deadline,
    };
    let error = reader.read(&mut [0; 1]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}
