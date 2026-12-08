//! M0 transport harness; no hosted auth backend or application data.
use super::*;
use rothcold_noise_protocol::v1::{Initiator, Outcome, ResultReader};
use std::{error::Error as StdError, fmt::Debug, fs};

type TestResult = std::result::Result<(), Box<dyn StdError>>;

fn noise_error(error: impl Debug) -> io::Error {
    io::Error::other(format!("Noise fixture: {error:?}"))
}

#[test]
fn official_bind_policy_does_not_change_selfhost_policy() -> TestResult {
    let documentation = "192.0.2.10:8768".parse::<SocketAddr>()?;
    assert!(hosted_native_address(documentation.ip()));
    assert!(!selfhost_native_address(documentation.ip()));
    for rejected in [
        "0.0.0.0",
        "255.255.255.255",
        "224.0.0.1",
        "::",
        "ff02::1",
        "::ffff:0.0.0.0",
        "::ffff:255.255.255.255",
        "::ffff:224.0.0.1",
    ] {
        assert!(
            !hosted_native_address(rejected.parse()?),
            "accepted {rejected}"
        );
    }
    assert!(parse_addr("host.fixture.invalid:8768").is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "launched only by script/test-host-m0 in a disposable network namespace"]
async fn hosted_endpoint_listener() -> TestResult {
    let config = Config::load_hosted()?;
    let listener = TcpListener::bind(config.native).await?;
    let keypair = v1::generate_keypair()?;
    let private = keypair.private.as_slice().try_into()?;
    let public: Key = keypair.public.as_slice().try_into()?;
    let ready = env::var("TEST_HOST_READY")?;
    fs::write(
        &ready,
        serde_json::to_vec(&(listener.local_addr()?, public))?,
    )?;
    fs::rename(&ready, format!("{ready}.published"))?;

    let (stream, _) = listener.accept().await?;
    let mut pipe = Pipe::Native(stream);
    let (transport, _) = handshake(&private, &mut pipe).await.map_err(noise_error)?;
    let mut link = Link {
        pipe,
        transport,
        deadline: Instant::now() + IDLE,
    };
    assert!(matches!(
        link.receive().await.map_err(noise_error)?,
        Record::Control(Request::Status)
    ));
    link.outcome(Outcome::Status {
        service: "rothcold-agent".into(),
        version: v1::VERSION,
        capabilities: vec![],
    })
    .await
    .map_err(noise_error)?;

    let (stream, _) = listener.accept().await?;
    let mut pipe = Pipe::Native(stream);
    assert!(handshake(&private, &mut pipe).await.is_err());
    let Pipe::Native(mut stream) = pipe else {
        unreachable!()
    };
    // The client sees EOF instead of a verifying responder handshake. Keep reading our
    // half of the socket so a premature auth write would fail the test.
    stream.shutdown().await?;
    let mut byte = [0];
    assert_eq!(
        stream.read(&mut byte).await?,
        0,
        "wrong pin client sent bytes beyond the initial handshake"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "launched only by script/test-host-m0 in a disposable network namespace"]
async fn hosted_endpoint_client() -> TestResult {
    let endpoint = env::var("TEST_HOST_ENDPOINT")?;
    let published = format!("{}.published", env::var("TEST_HOST_READY")?);
    let (bound, pin): (SocketAddr, Key) = serde_json::from_slice(&fs::read(published)?)?;
    let connect = || async {
        let stream = TcpStream::connect(&endpoint).await?;
        assert_eq!(stream.peer_addr()?, bound);
        Ok::<_, io::Error>(Pipe::Native(stream))
    };
    let mut pipe = connect().await?;
    let (initiator, bytes) = Initiator::start(pin)?;
    pipe.send(bytes.to_vec()).await.map_err(noise_error)?;
    let mut verified = initiator
        .verify(&pipe.receive().await.map_err(noise_error)?)
        .map_err(noise_error)?;
    let status = verified.request(&Request::Status).map_err(noise_error)?;
    pipe.send(status).await.map_err(noise_error)?;
    let Record::Control(Reply::ResultStart { size }) = verified
        .response(&pipe.receive().await.map_err(noise_error)?)
        .map_err(noise_error)?
    else {
        return Err("expected Status result".into());
    };
    let mut result = ResultReader::new(size).map_err(noise_error)?;
    let Record::Chunk { sequence, data } = verified
        .response(&pipe.receive().await.map_err(noise_error)?)
        .map_err(noise_error)?
    else {
        return Err("expected Status JSON".into());
    };
    result.chunk(sequence, &data).map_err(noise_error)?;
    assert!(matches!(
        verified
            .response(&pipe.receive().await.map_err(noise_error)?)
            .map_err(noise_error)?,
        Record::Control(Reply::ResultComplete)
    ));
    assert!(
        matches!(result.finish().map_err(noise_error)?, Outcome::Status { service, version: 1, capabilities } if service == "rothcold-agent" && capabilities.is_empty())
    );
    drop(pipe);

    let mut wrong = pin;
    wrong[0] ^= 1;
    let (initiator, bytes) = Initiator::start(wrong)?;
    let mut pipe = connect().await?;
    pipe.send(bytes.to_vec()).await.map_err(noise_error)?;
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
        pipe.send(verified.request(&request).map_err(noise_error)?)
            .await
            .map_err(noise_error)?;
        return Err("wrong pin unexpectedly verified".into());
    }
    Ok(())
}
