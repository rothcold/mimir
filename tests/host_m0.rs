//! M0 transport harness; no hosted auth backend or application data.
use super::*;
use rothcold_noise_protocol::v1::{Initiator, Outcome, ResultReader};
use std::{fs, net::Ipv4Addr};

#[test]
fn official_bind_policy_does_not_change_selfhost_policy() {
    let documentation = "192.0.2.10:8768".parse::<SocketAddr>().unwrap();
    assert!(hosted_native_address(documentation.ip()));
    assert!(!selfhost_native_address(documentation.ip()));
    for rejected in [
        Ipv4Addr::UNSPECIFIED,
        Ipv4Addr::BROADCAST,
        Ipv4Addr::new(224, 0, 0, 1),
    ] {
        assert!(!hosted_native_address(rejected.into()));
    }
    assert!(parse_addr("host.fixture.invalid:8768").is_err());
}

#[tokio::test]
#[ignore = "launched only by script/test-host-m0 in a disposable network namespace"]
async fn hosted_endpoint_listener() {
    let config = Config::load_hosted().unwrap();
    let listener = TcpListener::bind(config.native).await.unwrap();
    let keypair = v1::generate_keypair().unwrap();
    let private = keypair.private.as_slice().try_into().unwrap();
    let public: Key = keypair.public.as_slice().try_into().unwrap();
    let ready = env::var("TEST_HOST_READY").unwrap();
    fs::write(
        &ready,
        serde_json::to_vec(&(listener.local_addr().unwrap(), public)).unwrap(),
    )
    .unwrap();
    fs::rename(&ready, format!("{ready}.published")).unwrap();

    let (stream, _) = listener.accept().await.unwrap();
    let mut pipe = Pipe::Native(stream);
    let (transport, _) = handshake(&private, &mut pipe).await.ok().unwrap();
    let mut link = Link {
        pipe,
        transport,
        deadline: Instant::now() + IDLE,
    };
    assert!(matches!(
        link.receive().await.ok(),
        Some(Record::Control(Request::Status))
    ));
    link.outcome(Outcome::Status {
        service: "rothcold-agent".into(),
        version: v1::VERSION,
        capabilities: vec![],
    })
    .await
    .ok()
    .unwrap();

    let (stream, _) = listener.accept().await.unwrap();
    let mut pipe = Pipe::Native(stream);
    assert!(handshake(&private, &mut pipe).await.is_err());
    let Pipe::Native(mut stream) = pipe else {
        unreachable!()
    };
    // The client sees EOF instead of a verifying responder handshake. Keep reading our
    // half of the socket so a premature auth write would fail the test.
    stream.shutdown().await.unwrap();
    let mut byte = [0];
    assert_eq!(
        stream.read(&mut byte).await.unwrap(),
        0,
        "wrong pin client sent bytes beyond the initial handshake"
    );
}

#[tokio::test]
#[ignore = "launched only by script/test-host-m0 in a disposable network namespace"]
async fn hosted_endpoint_client() {
    let endpoint = env::var("TEST_HOST_ENDPOINT").unwrap();
    let published = format!("{}.published", env::var("TEST_HOST_READY").unwrap());
    let (bound, pin): (SocketAddr, Key) =
        serde_json::from_slice(&fs::read(published).unwrap()).unwrap();
    let connect = || async {
        let stream = TcpStream::connect(&endpoint).await.unwrap();
        assert_eq!(stream.peer_addr().unwrap(), bound);
        Pipe::Native(stream)
    };
    let mut pipe = connect().await;
    let (initiator, bytes) = Initiator::start(pin).unwrap();
    pipe.send(bytes.to_vec()).await.ok().unwrap();
    let mut verified = initiator
        .verify(&pipe.receive().await.ok().unwrap())
        .unwrap();
    let status = verified.request(&Request::Status).unwrap();
    pipe.send(status).await.ok().unwrap();
    let Record::Control(Reply::ResultStart { size }) = verified
        .response(&pipe.receive().await.ok().unwrap())
        .unwrap()
    else {
        panic!("expected Status result")
    };
    let mut result = ResultReader::new(size).unwrap();
    let Record::Chunk { sequence, data } = verified
        .response(&pipe.receive().await.ok().unwrap())
        .unwrap()
    else {
        panic!("expected Status JSON")
    };
    result.chunk(sequence, &data).unwrap();
    assert!(matches!(
        verified
            .response(&pipe.receive().await.ok().unwrap())
            .unwrap(),
        Record::Control(Reply::ResultComplete)
    ));
    assert!(
        matches!(result.finish().unwrap(), Outcome::Status { service, version: 1, capabilities } if service == "rothcold-agent" && capabilities.is_empty())
    );
    drop(pipe);

    let mut wrong = pin;
    wrong[0] ^= 1;
    let (initiator, bytes) = Initiator::start(wrong).unwrap();
    let mut pipe = connect().await;
    pipe.send(bytes.to_vec()).await.ok().unwrap();
    if let Some(mut verified) = pipe
        .receive()
        .await
        .ok()
        .and_then(|reply| initiator.verify(&reply).ok())
    {
        let request = Request::LoginNativePassword {
            pin: wrong,
            username: "fixture-owner".into(),
            password: "vector-placeholder".into(),
            name: "Fixture iPhone".into(),
        };
        pipe.send(verified.request(&request).unwrap())
            .await
            .ok()
            .unwrap();
        panic!("wrong pin unexpectedly verified");
    }
}
