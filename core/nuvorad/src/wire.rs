//! The Wyoming protocol, which Home Assistant and speech programs use: one line of JSON for each event, then
//! more JSON and raw sound.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

/// The speech service of the Voice app.
pub const SPEECH: &str = "127.0.0.1:10300";
const LIMIT: usize = 4 << 20;

#[derive(Debug, Default)]
pub struct Event {
    pub kind: String,
    pub data: Value,
    pub sound: Vec<u8>,
}
pub async fn read(r: &mut (impl AsyncBufRead + Unpin)) -> Result<Option<Event>> {
    let mut line = vec![];
    if r.take(LIMIT as u64).read_until(b'\n', &mut line).await? == 0 {
        return Ok(None);
    }
    let mut h: Value = serde_json::from_slice(&line)?;
    let mut parts = [vec![], vec![]];
    for (k, b) in ["data_length", "payload_length"].into_iter().zip(&mut parts) {
        let n = h[k].as_u64().unwrap_or(0) as usize;
        if n > LIMIT {
            bail!("a message is too large");
        }
        *b = vec![0; n];
        r.read_exact(b).await?;
    }
    let [more, sound] = parts;
    let mut data = h["data"].take();
    if !more.is_empty() {
        match (data.as_object_mut(), serde_json::from_slice(&more)?) {
            (Some(a), Value::Object(b)) => a.extend(b),
            (_, v) => data = v,
        }
    }
    Ok(Some(Event { kind: h["type"].as_str().unwrap_or("").into(), data, sound }))
}
pub async fn write(w: &mut (impl AsyncWrite + Unpin), kind: &str, data: Value, sound: &[u8]) -> Result<()> {
    let d = data.to_string();
    let mut b = json!({ "type": kind, "version": "1.8.0", "data_length": d.len(), "payload_length": sound.len() }).to_string().into_bytes();
    b.push(b'\n');
    b.extend(d.as_bytes());
    b.extend(sound);
    Ok(w.write_all(&b).await?)
}
pub async fn open(to: &str) -> Result<(BufReader<OwnedReadHalf>, OwnedWriteHalf)> {
    let c = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(to)).await.context("no answer in time")??;
    c.set_nodelay(true)?;
    let (r, w) = c.into_split();
    Ok((BufReader::new(r), w))
}
/// Send a recording and wait for its text.
pub async fn transcribe(to: &str, data: Value, rate: u32, pcm: &[u8]) -> Result<String> {
    let (mut r, mut w) = open(to).await?;
    let form = json!({ "rate": rate, "width": 2, "channels": 1 });
    write(&mut w, "transcribe", data, &[]).await?;
    write(&mut w, "audio-start", form.clone(), &[]).await?;
    for c in pcm.chunks(32_000) {
        write(&mut w, "audio-chunk", form.clone(), c).await?;
    }
    write(&mut w, "audio-stop", json!({}), &[]).await?;
    while let Some(e) = read(&mut r).await? {
        match e.kind.as_str() {
            "transcript" => return Ok(e.data["text"].as_str().unwrap_or("").trim().to_owned()),
            "error" => bail!("{}", e.data["text"].as_str().unwrap_or("it stopped with an error")),
            _ => {}
        }
    }
    bail!("it closed the connection without an answer")
}
/// The next piece of speech, after `synthesize` was sent; nothing at its end.
pub async fn spoken(r: &mut (impl AsyncBufRead + Unpin)) -> Result<Option<(u32, Vec<u8>)>> {
    while let Some(e) = read(r).await? {
        match e.kind.as_str() {
            "audio-chunk" => {
                if e.data["width"].as_u64().unwrap_or(2) != 2 {
                    bail!("only 16-bit sound is supported");
                }
                let rate = e.data["rate"].as_u64().filter(|r| (8000..=192_000).contains(r)).context("it sent sound of an unknown kind")? as u32;
                let sound = if e.data["channels"].as_u64().unwrap_or(1) > 1 { common::wav::bytes(&common::wav::mono(&e.sound, e.data["channels"].as_u64().unwrap_or(1).min(8) as usize)) } else { e.sound };
                return Ok(Some((rate, sound)));
            }
            "audio-stop" => return Ok(None),
            "error" => bail!("{}", e.data["text"].as_str().unwrap_or("it stopped with an error")),
            _ => {}
        }
    }
    bail!("it closed the connection without an answer")
}
/// The user that owns the other end of a connection on this machine, which came from `port` to `mine`.
/// Both ends count: the system gives out one port several times at once when the connections lead to different places,
/// so the port alone can belong to a stranger. A closed connection that is still listed (state 06) has no owner.
pub fn owner_of(port: u16, mine: u16, table: &str) -> Option<u32> {
    let (from, to) = (format!("0100007F:{port:04X}"), format!("0100007F:{mine:04X}"));
    table.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|f| f.get(1) == Some(&from.as_str()) && f.get(2) == Some(&to.as_str()) && f.get(3) != Some(&"06"))?.get(7)?.parse().ok()
}
/// Whether a program of this user is at the other end of a connection from this machine to the port `mine`.
pub async fn is_from(user: u32, from: std::net::SocketAddr, mine: u16) -> bool {
    // The list can miss a line while other connections come and go. It never shows a wrong owner.
    for wait in [0, 5, 20, 60] {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        if let Some(u) = owner_of(from.port(), mine, &tokio::fs::read_to_string("/proc/net/tcp").await.unwrap_or_default()) {
            return u == user;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn events_survive_a_round_trip() {
        let mut b = vec![];
        write(&mut b, "audio-chunk", json!({ "rate": 16000 }), &[1, 2]).await.unwrap();
        write(&mut b, "audio-stop", json!({}), &[]).await.unwrap();
        let mut r = b.as_slice();
        assert_eq!(spoken(&mut r).await.unwrap(), Some((16000, vec![1, 2])));
        assert_eq!(spoken(&mut r).await.unwrap(), None);
        assert!(read(&mut r).await.unwrap().is_none());
        assert!(read(&mut &b"{\"type\":\"x\",\"payload_length\":99999999999}\n"[..]).await.is_err());
    }
    #[test]
    fn the_other_end_of_a_connection_is_known() {
        let line = |from: u16, to: u16, state: &str, user: u32| format!("   0: 0100007F:{from:04X} 0100007F:{to:04X} {state} 00000000:00000000 00:00000000 00000000  {user}        0 2 1\n");
        let own = line(10302, 50000, "01", 5) + &line(50000, 10302, "01", 2156);
        assert_eq!(owner_of(50000, 10302, &own), Some(2156));
        assert_eq!(owner_of(1, 10302, &own), None);
        // The same port of somebody else, on the way to another place or already closed, changes nothing.
        let others = line(50000, 8080, "01", 7) + &line(50000, 443, "06", 0);
        assert_eq!(owner_of(50000, 10302, &(others.clone() + &own)), Some(2156));
        assert_eq!(owner_of(50000, 10302, &(line(50000, 8080, "01", 2156) + &line(50000, 10302, "01", 7))), Some(7));
        assert_eq!(owner_of(50000, 10302, &others), None);
    }
}
