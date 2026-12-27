use rothcold_noise_protocol::v1::{self, Attachment, ErrorCode, Record, Reply, Request};
use std::sync::{Arc, Mutex};
use zeroize::Zeroize;

#[derive(uniffi::Error, thiserror::Error, Debug)]
pub enum NoiseFailure {
    #[error("Cannot verify the independently supplied responder pin")]
    Identity,
    #[error("Invalid Noise v1 record or operation")]
    InvalidRecord,
}

#[derive(uniffi::Object)]
pub struct NativeHandshake(Mutex<Option<v1::Initiator>>);

#[derive(uniffi::Record)]
pub struct HandshakeStart {
    pub handshake: Arc<NativeHandshake>,
    pub first: Vec<u8>,
}

#[uniffi::export]
pub fn start_native_handshake(pin: Vec<u8>) -> Result<HandshakeStart, NoiseFailure> {
    let (initiator, first) =
        v1::Initiator::start(pin.try_into().map_err(|_| NoiseFailure::Identity)?)
            .map_err(|_| NoiseFailure::Identity)?;
    Ok(HandshakeStart {
        handshake: Arc::new(NativeHandshake(Mutex::new(Some(initiator)))),
        first: first.to_vec(),
    })
}

#[uniffi::export]
impl NativeHandshake {
    pub fn verify(&self, reply: Vec<u8>) -> Result<Arc<NativeCodec>, NoiseFailure> {
        let initiator = self
            .0
            .lock()
            .map_err(|_| NoiseFailure::InvalidRecord)?
            .take()
            .ok_or(NoiseFailure::InvalidRecord)?;
        let client = initiator
            .verify(&reply)
            .map_err(|_| NoiseFailure::Identity)?;
        Ok(Arc::new(NativeCodec(Mutex::new(Codec {
            client,
            result: None,
        }))))
    }
}

#[derive(uniffi::Object)]
pub struct NativeCodec(Mutex<Codec>);

struct Codec {
    client: v1::VerifiedClient,
    result: Option<v1::ResultReader>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct NativeAttachment {
    pub id: String,
    pub filename: String,
    pub mime: String,
    pub kind: String,
    pub size: u64,
}

impl From<Attachment> for NativeAttachment {
    fn from(file: Attachment) -> Self {
        Self {
            id: file.id,
            filename: file.filename,
            mime: file.mime,
            kind: file.kind,
            size: file.size,
        }
    }
}

#[derive(uniffi::Enum)]
pub enum Rejection {
    Unauthorized,
    Invalid,
    Busy,
    Missing,
    Conflict,
    Limit,
    RateLimited,
    Storage,
}

impl From<ErrorCode> for Rejection {
    fn from(code: ErrorCode) -> Self {
        match code {
            ErrorCode::Unauthorized => Self::Unauthorized,
            ErrorCode::Invalid => Self::Invalid,
            ErrorCode::Busy => Self::Busy,
            ErrorCode::Missing => Self::Missing,
            ErrorCode::Conflict => Self::Conflict,
            ErrorCode::Limit => Self::Limit,
            ErrorCode::RateLimited => Self::RateLimited,
            ErrorCode::Storage => Self::Storage,
        }
    }
}

#[derive(uniffi::Enum)]
pub enum NativeReply {
    ResultPending,
    Outcome { json: Vec<u8> },
    Rejected { code: Rejection, message: String },
    UploadReady,
    UploadChunkAccepted { sequence: u32 },
    UploadComplete { attachment: NativeAttachment },
    DownloadStart { attachment: NativeAttachment },
    DownloadChunk { sequence: u32, bytes: Vec<u8> },
    DownloadComplete,
    DownloadCancelled,
}

#[uniffi::export]
impl NativeCodec {
    /// Only a shared v1 Request can be sealed; this is not an arbitrary plaintext tunnel.
    pub fn request(&self, mut json: Vec<u8>) -> Result<Vec<u8>, NoiseFailure> {
        let request = serde_json::from_slice::<Request>(&json);
        json.zeroize();
        let mut request = request.map_err(|_| NoiseFailure::InvalidRecord)?;
        let result = (|| {
            let mut codec = self.0.lock().map_err(|_| NoiseFailure::InvalidRecord)?;
            if codec.result.is_some() {
                return Err(NoiseFailure::InvalidRecord);
            }
            codec
                .client
                .request(&request)
                .map_err(|_| NoiseFailure::InvalidRecord)
        })();
        match &mut request {
            Request::LoginNative { owner_token, .. } => owner_token.zeroize(),
            Request::LoginNativePassword { password, .. } => password.zeroize(),
            Request::ResumeNative { credential, .. } => credential.zeroize(),
            _ => {}
        }
        result
    }

    pub fn upload_chunk(&self, sequence: u32, bytes: Vec<u8>) -> Result<Vec<u8>, NoiseFailure> {
        let mut codec = self.0.lock().map_err(|_| NoiseFailure::InvalidRecord)?;
        if codec.result.is_some() {
            return Err(NoiseFailure::InvalidRecord);
        }
        codec
            .client
            .upload_chunk(sequence, &bytes)
            .map_err(|_| NoiseFailure::InvalidRecord)
    }

    pub fn response(&self, packet: Vec<u8>) -> Result<NativeReply, NoiseFailure> {
        let invalid = |_| NoiseFailure::InvalidRecord;
        let mut codec = self.0.lock().map_err(|_| NoiseFailure::InvalidRecord)?;
        let record = codec.client.response(&packet).map_err(invalid)?;
        if let Some(reader) = &mut codec.result {
            return match record {
                Record::Chunk { sequence, data } => {
                    reader.chunk(sequence, &data).map_err(invalid)?;
                    Ok(NativeReply::ResultPending)
                }
                Record::Control(Reply::ResultComplete) => {
                    let outcome = codec
                        .result
                        .take()
                        .ok_or(NoiseFailure::InvalidRecord)?
                        .finish()
                        .map_err(invalid)?;
                    let json =
                        serde_json::to_vec(&outcome).map_err(|_| NoiseFailure::InvalidRecord)?;
                    Ok(NativeReply::Outcome { json })
                }
                _ => Err(NoiseFailure::InvalidRecord),
            };
        }
        Ok(match record {
            Record::Control(Reply::ResultStart { size }) => {
                codec.result = Some(v1::ResultReader::new(size).map_err(invalid)?);
                NativeReply::ResultPending
            }
            Record::Control(Reply::Error { code, message }) => NativeReply::Rejected {
                code: code.into(),
                message,
            },
            Record::Control(Reply::UploadReady) => NativeReply::UploadReady,
            Record::Control(Reply::UploadChunkAccepted { sequence }) => {
                NativeReply::UploadChunkAccepted { sequence }
            }
            Record::Control(Reply::UploadComplete { attachment }) => NativeReply::UploadComplete {
                attachment: attachment.into(),
            },
            Record::Control(Reply::DownloadStart { attachment }) => NativeReply::DownloadStart {
                attachment: attachment.into(),
            },
            Record::Chunk { sequence, data } => NativeReply::DownloadChunk {
                sequence,
                bytes: data,
            },
            Record::Control(Reply::DownloadComplete) => NativeReply::DownloadComplete,
            Record::Control(Reply::DownloadCancelled) => NativeReply::DownloadCancelled,
            _ => return Err(NoiseFailure::InvalidRecord),
        })
    }
}

#[uniffi::export]
pub fn native_chunk_bytes() -> u32 {
    v1::CHUNK_BYTES as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::error::Error;

    #[test]
    fn native_codec_round_trips_host_v1_vectors() -> Result<(), Box<dyn Error>> {
        let vectors: Value = serde_json::from_str(include_str!(
            "../../../server/noise-protocol/vectors/host-v1.json"
        ))?;
        let multi_agent: Value = serde_json::from_str(include_str!(
            "../../../server/noise-protocol/vectors/multi-agent-v1.json"
        ))?;
        let key = v1::generate_keypair()?;
        let pin: [u8; 32] = key.public.as_slice().try_into()?;
        let private = key.private.as_slice().try_into()?;
        let start = start_native_handshake(pin.to_vec())?;
        let mut responder = v1::responder(private)?;
        assert_eq!(responder.read_message(&start.first, &mut [])?, 0);
        let mut first = [0; v1::HANDSHAKE_PACKET];
        assert_eq!(responder.write_message(&[], &mut first)?, first.len());
        let mut server = responder.into_transport_mode()?;
        let codec = start.handshake.verify(first.to_vec())?;

        let mut requests = vectors["requests"]
            .as_array()
            .ok_or("missing requests")?
            .clone();
        requests.retain(|request| request["type"] != "register_browser_password");
        let login = requests
            .iter_mut()
            .find(|request| request["type"] == "login_native_password")
            .ok_or("missing password login vector")?;
        assert!(matches!(
            codec.request(serde_json::to_vec(login)?),
            Err(NoiseFailure::InvalidRecord)
        ));
        login["pin"] = json!(pin);
        requests.push(json!({"type":"change_password","current_password":" spaced password ","new_password":"new password 值"}));
        requests.extend(
            multi_agent["requests"]
                .as_array()
                .ok_or("missing MA requests")?
                .iter()
                .cloned(),
        );
        for expected in requests {
            let packet = codec.request(serde_json::to_vec(&expected)?)?;
            let Record::Control(request) = v1::open::<Request>(&mut server, &packet)
                .map_err(|_| NoiseFailure::InvalidRecord)?
            else {
                return Err("expected a typed v1 request".into());
            };
            assert_eq!(serde_json::to_value(request)?, expected);
        }

        let mut outcomes = vectors["outcomes"]
            .as_array()
            .ok_or("missing outcomes")?
            .clone();
        let mut status = outcomes[1].clone();
        let capabilities = status["capabilities"]
            .as_array_mut()
            .ok_or("missing capabilities")?;
        capabilities.extend([json!("change_password_v1"), json!("future_capability_v1")]);
        outcomes.push(status);
        outcomes.push(json!({"type":"password_changed"}));
        let mut with_times = outcomes
            .iter()
            .find(|outcome| outcome["type"] == "history_changes")
            .ok_or("missing history changes vector")?
            .clone();
        with_times["items"][0]["sent_at"] = json!(9007199254740993_i64);
        with_times["items"][0]["answered_at"] = json!(9007199254740994_i64);
        outcomes.push(with_times);
        outcomes.push(json!({"type":"turn_updates", "page":{"items":[
            {"id":"recorded", "kind":"progress", "text":"progress", "choices":[], "recorded_at":1710000000},
            {"id":"legacy", "kind":"commentary", "text":"unknown time", "choices":[]}
        ],"next":null}}));
        outcomes.push(json!({"type":"turn_sent","id":"turn","fresh":true,"sent_at":1710000001}));
        outcomes.push(json!({"type":"thread_started","id":"thread","title":"Thread","channel":"general","fresh":false,"sent_at":1710000002}));

        outcomes.extend(
            multi_agent["outcomes"]
                .as_array()
                .ok_or("missing MA outcomes")?
                .iter()
                .cloned(),
        );
        for mut expected in outcomes {
            let body = serde_json::to_vec(&expected)?;
            let begin = v1::seal_control(
                &mut server,
                &Reply::ResultStart {
                    size: u64::try_from(body.len())?,
                },
            )
            .map_err(|_| NoiseFailure::InvalidRecord)?;
            assert!(matches!(codec.response(begin)?, NativeReply::ResultPending));
            for (index, chunk) in body.chunks(v1::CHUNK_BYTES).enumerate() {
                let chunk = v1::seal_chunk(&mut server, u32::try_from(index)?, chunk)
                    .map_err(|_| NoiseFailure::InvalidRecord)?;
                assert!(matches!(codec.response(chunk)?, NativeReply::ResultPending));
            }
            let complete = v1::seal_control(&mut server, &Reply::ResultComplete)
                .map_err(|_| NoiseFailure::InvalidRecord)?;
            let NativeReply::Outcome { json } = codec.response(complete)? else {
                return Err("expected a typed v1 outcome".into());
            };
            if expected["capabilities"][4] == "future_capability_v1" {
                expected["capabilities"][4] = json!("unknown");
            }
            assert_eq!(serde_json::from_slice::<Value>(&json)?, expected);
        }
        for invalid in multi_agent["invalid_requests"]
            .as_array()
            .ok_or("missing MA invalid requests")?
        {
            assert!(
                matches!(
                    codec.request(serde_json::to_vec(invalid)?),
                    Err(NoiseFailure::InvalidRecord)
                ),
                "expected invalid MA request to be rejected: {invalid}"
            );
        }
        for error_item in multi_agent["errors"]
            .as_array()
            .ok_or("missing MA errors")?
        {
            let reply: Reply = serde_json::from_value(error_item.clone())?;
            let packet = v1::seal_control(&mut server, &reply)
                .map_err(|_| NoiseFailure::InvalidRecord)?;
            let NativeReply::Rejected { message, .. } = codec.response(packet)? else {
                return Err("expected a rejected reply".into());
            };
            assert_eq!(message, error_item["message"].as_str().ok_or("missing message")?);
        }
        Ok(())
    }

    #[test]
    fn native_handshake_wrong_pin_cannot_produce_a_codec() -> Result<(), Box<dyn Error>> {
        let key = v1::generate_keypair()?;
        let mut responder = v1::responder(key.private.as_slice().try_into()?)?;
        let mut wrong_pin = key.public;
        wrong_pin[0] ^= 1;
        let start = start_native_handshake(wrong_pin)?;
        let mut reply = [0; v1::HANDSHAKE_PACKET];
        assert!(responder.read_message(&start.first, &mut []).is_err());
        assert!(matches!(
            start.handshake.verify(reply.to_vec()),
            Err(NoiseFailure::Identity)
        ));
        // A failed verification consumes the initiator; it cannot later seal a request.
        reply[0] ^= 1;
        assert!(matches!(
            start.handshake.verify(reply.to_vec()),
            Err(NoiseFailure::InvalidRecord)
        ));
        Ok(())
    }
}
