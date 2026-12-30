//! The connection against a made-up voice server on this machine: a
//! websocket and a UDP socket that follow the order Discord's messages come
//! in, without end-to-end encryption.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use kc_core::Snowflake;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, frame::coding::CloseCode};

use crate::connection::{VoiceEvent, VoiceHandle, VoiceParams, connect};
use crate::rtp::{PT_H264, PT_OPUS, RtpHeader};
use crate::srtp::{Mode, Srtp};

const AUDIO_SSRC: u32 = 1000;
const VIDEO_SSRC: u32 = 1001;
const KEY: [u8; 32] = [7; 32];

struct Server {
    ws: WebSocketStream<TcpStream>,
    udp: UdpSocket,
}

impl Server {
    /// Waits for the client's message `op`.
    async fn expect(&mut self, op: i64) -> Value {
        loop {
            let message = timeout(Duration::from_secs(5), self.ws.next())
                .await
                .expect("the client says something")
                .expect("the client is there")
                .expect("a whole message");
            if let Message::Text(text) = message {
                let value: Value = serde_json::from_str(&text).unwrap();
                if value["op"].as_i64() == Some(op) {
                    return value;
                }
            }
        }
    }

    async fn say(&mut self, value: Value) {
        self.ws.send(Message::text(value.to_string())).await.unwrap();
    }

    /// Everything up to the session description.
    async fn welcome(&mut self) {
        self.expect(0).await;
        self.say(json!({"op": 8, "d": {"heartbeat_interval": 100}})).await;
        self.say(json!({"op": 2, "d": {
            "ssrc": AUDIO_SSRC,
            "ip": "127.0.0.1",
            "port": self.udp.local_addr().unwrap().port(),
            "modes": ["aead_aes256_gcm_rtpsize"],
            "streams": [{"ssrc": VIDEO_SSRC, "rtx_ssrc": VIDEO_SSRC + 1}],
        }}))
        .await;
        let mut asked = [0u8; 74];
        let (_, client) = self.udp.recv_from(&mut asked).await.unwrap();
        let mut answer = [0u8; 74];
        answer[8..17].copy_from_slice(b"127.0.0.1");
        answer[72..].copy_from_slice(&client.port().to_be_bytes());
        self.udp.send_to(&answer, client).await.unwrap();
        self.expect(1).await;
        self.say(json!({"op": 4, "d": {
            "mode": "aead_aes256_gcm_rtpsize",
            "secret_key": KEY,
            "dave_protocol_version": 0,
        }}))
        .await;
    }

    /// As [`Self::media`], while every heartbeat is answered: for what takes
    /// a slow computer longer than a server may be silent.
    async fn media_kept_alive(&mut self) -> (RtpHeader, Vec<u8>) {
        let srtp = Srtp::new(Mode::Aes256GcmRtpsize, &KEY).unwrap();
        let mut buffer = [0u8; 2048];
        loop {
            tokio::select! {
                got = self.udp.recv_from(&mut buffer) => {
                    let length = got.unwrap().0;
                    if let Some((header, _)) = RtpHeader::parse(&buffer[..length]) {
                        return (header, srtp.decrypt(&buffer[..length]).unwrap());
                    }
                }
                message = self.ws.next() => {
                    let message = message.expect("the client is there").expect("a whole message");
                    let Message::Text(text) = message else { continue };
                    let value: Value = serde_json::from_str(&text).unwrap();
                    if value["op"] == 3 {
                        self.say(json!({"op": 6, "d": {"t": value["d"]["t"]}})).await;
                    }
                }
            }
        }
    }

    /// The next media packet: its header and what it carried.
    async fn media(&self, wait: Duration) -> Option<(RtpHeader, Vec<u8>)> {
        let srtp = Srtp::new(Mode::Aes256GcmRtpsize, &KEY).unwrap();
        let mut buffer = [0u8; 2048];
        loop {
            let (length, _) = timeout(wait, self.udp.recv_from(&mut buffer)).await.ok()?.unwrap();
            if let Some((header, _)) = RtpHeader::parse(&buffer[..length]) {
                return Some((header, srtp.decrypt(&buffer[..length]).unwrap()));
            }
        }
    }
}

/// A client that has just been told to connect, and the server it reaches.
async fn meet() -> (VoiceHandle, mpsc::UnboundedReceiver<VoiceEvent>, Server) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let id = Snowflake::new;
    let params = VoiceParams {
        server_id: id(1),
        channel_id: id(1),
        user_id: id(2),
        session_id: "session".into(),
        token: "token".into(),
        endpoint: listener.local_addr().unwrap().to_string(),
        video: true,
        screen: false,
        dave_channel_id: id(1),
        receive_only: false,
    };
    let (events_tx, events) = mpsc::unbounded_channel();
    let handle = connect(params, events_tx).await.unwrap();
    let (socket, _) = timeout(Duration::from_secs(5), listener.accept())
        .await
        .expect("the client connects")
        .unwrap();
    let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    (handle, events, Server { ws, udp })
}

/// The first event `wanted` picks out.
async fn event<T>(
    events: &mut mpsc::UnboundedReceiver<VoiceEvent>,
    wanted: impl Fn(&VoiceEvent) -> Option<T>,
) -> T {
    timeout(Duration::from_secs(5), async {
        loop {
            let event = events.recv().await.expect("the connection still reports");
            if let Some(found) = wanted(&event) {
                return found;
            }
        }
    })
    .await
    .expect("the event comes")
}

fn ready(event: &VoiceEvent) -> Option<()> {
    matches!(event, VoiceEvent::Ready { .. }).then_some(())
}

fn closed(event: &VoiceEvent) -> Option<Option<u16>> {
    match event {
        VoiceEvent::Closed { code, .. } => Some(*code),
        _ => None,
    }
}

#[tokio::test]
async fn a_session_refused_while_connecting_says_so_in_its_code() {
    let (_handle, mut events, mut server) = meet().await;
    server.expect(0).await;
    server
        .ws
        .close(Some(CloseFrame {
            code: CloseCode::from(4006),
            reason: "Session is no longer valid.".into(),
        }))
        .await
        .unwrap();
    assert_eq!(event(&mut events, closed).await, Some(4006));
}

#[tokio::test]
async fn sound_from_before_the_call_was_up_is_not_sent_late() {
    let (handle, mut events, mut server) = meet().await;
    // A second of speech while the connection is being made.
    for _ in 0..50 {
        handle.send_audio(vec![0x78, 1, 2, 3], 20);
    }
    server.welcome().await;
    event(&mut events, ready).await;
    handle.send_audio(vec![0x78, 9, 9, 9], 20);
    let mut heard = Vec::new();
    while let Some((header, payload)) = server.media(Duration::from_millis(300)).await {
        assert_eq!((header.payload_type, header.ssrc), (PT_OPUS, AUDIO_SSRC));
        heard.push(payload);
    }
    // The silence that opens the path, then what is said now.
    assert_eq!(heard, [vec![0xF8, 0xFF, 0xFE], vec![0x78, 9, 9, 9]]);
}

#[tokio::test]
async fn a_packet_that_cannot_be_sent_does_not_end_the_call() {
    let (handle, mut events, mut server) = meet().await;
    server.welcome().await;
    event(&mut events, ready).await;
    // More than a datagram holds: refused by the system, like everything
    // is while there is no network.
    handle.send_audio(vec![0x78; 70_000], 20);
    handle.send_audio(vec![0x78, 5], 20);
    let mut last = None;
    while let Some((_, payload)) = server.media(Duration::from_millis(300)).await {
        last = Some(payload);
    }
    assert_eq!(last, Some(vec![0x78, 5]));
}

#[tokio::test]
async fn a_server_that_went_quiet_is_noticed_and_one_that_answers_is_kept() {
    let (_handle, mut events, mut server) = meet().await;
    server.welcome().await;
    event(&mut events, ready).await;
    // Twice as long as it may be silent, with every heartbeat answered.
    let answering = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < answering {
        let heartbeat = server.expect(3).await;
        server.say(json!({"op": 6, "d": {"t": heartbeat["d"]["t"]}})).await;
    }
    while let Ok(event) = events.try_recv() {
        assert!(closed(&event).is_none(), "{event:?}");
    }
    // Then nothing, though the socket stays open: a network that went away.
    assert_eq!(event(&mut events, closed).await, None);
}

#[tokio::test]
async fn video_leaves_whole_and_in_order_with_sound_in_between() {
    let (handle, mut events, mut server) = meet().await;
    server.welcome().await;
    event(&mut events, ready).await;
    // Part of a stream: frames of a delimiter and four slices every 50 ms, as a
    // hardware encoder makes them, and sound every 20 ms.
    let sender = tokio::spawn(async move {
        let mut frame = vec![0, 0, 0, 1, 0x09, 0x10];
        for _ in 0..4 {
            frame.extend_from_slice(&[0, 0, 0, 1, 0x41, 0x9A]);
            frame.extend(std::iter::repeat_n(0x55, 250));
        }
        for tick in 0..70 {
            if tick % 2 == 0 {
                handle.send_soundshare_audio(vec![0x78, 1, 2, 3], 20);
            }
            if tick % 5 == 0 {
                handle.send_video(frame.clone(), 50);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        handle
    });
    let mut video: Vec<(u16, u32)> = Vec::new();
    while video.len() < 14 * 5 {
        let next = timeout(Duration::from_secs(20), server.media_kept_alive()).await;
        let (header, _) = next.unwrap_or_else(|_| panic!("only {} packets came", video.len()));
        if header.payload_type == PT_H264 {
            video.push((header.sequence, header.timestamp));
        }
    }
    // And nothing after.
    let _handle = sender.await.unwrap();
    while let Some((header, _)) = server.media(Duration::from_millis(300)).await {
        assert_ne!(header.payload_type, PT_H264);
    }
    assert_eq!(video.len(), 14 * 5);
    assert!(video.windows(2).all(|pair| pair[1].0 == pair[0].0.wrapping_add(1)));
}
