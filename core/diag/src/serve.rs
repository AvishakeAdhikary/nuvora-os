//! Object detection service for the dashboard and other local programs. Listens on this machine only.
use crate::cpu::Cpu;
use crate::npu::{self, Found, MODEL, Npu};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

const LIMIT: usize = 20 << 20;

enum Engine {
    Npu(Npu),
    Cpu(Cpu),
}
impl Engine {
    /// The NPU when it can really run the model, otherwise the processor. The vendor library can end the
    /// process when something is wrong, so a child process tries first.
    /// Returns the reason too when the owner asked for the NPU or would have got it.
    fn open(model: Option<&str>, want: &str) -> Result<(Engine, Option<&'static str>)> {
        let mut why = None;
        if want != "cpu" && !npu::present() {
            why = Some("This machine has no NPU that is ready for use.");
        } else if want != "cpu" {
            if std::process::Command::new(std::env::current_exe()?).arg("npu").stdout(std::process::Stdio::null()).status()?.success() {
                return Ok((Engine::Npu(Npu::open(MODEL)?), None));
            }
            why = Some("The NPU failed the test.");
            eprintln!("the NPU could not run the model");
        }
        Ok((Engine::Cpu(Cpu::open(model.context("the NPU is not available and no model for the processor was given")?)?), why))
    }
    fn name(&self) -> &'static str {
        match self {
            Engine::Npu(_) => "NPU",
            Engine::Cpu(_) => "processor",
        }
    }
}

pub fn run(port: u16, model: Option<&str>, want: &str) -> Result<()> {
    let (mut e, why) = Engine::open(model, want)?;
    let l = TcpListener::bind(("127.0.0.1", port))?;
    println!("Object detection runs on the {}", e.name());
    // The engine does one picture at a time, so requests are answered one after another.
    for s in l.incoming().flatten() {
        let _ = answer(s, &mut e, why);
    }
    Ok(())
}
fn answer(s: TcpStream, engine: &mut Engine, why: Option<&str>) -> Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    s.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut out = s.try_clone()?;
    let (code, v) = match request(&mut BufReader::new(s), engine, why) {
        Ok(v) => ("200 OK", v),
        Err(e) => ("400 Bad Request", json!({ "error": format!("{e:#}") })),
    };
    let b = v.to_string();
    out.write_all(format!("HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len()).as_bytes())?;
    Ok(())
}
fn request(r: &mut BufReader<TcpStream>, engine: &mut Engine, why: Option<&str>) -> Result<Value> {
    let (first, len) = head(r)?;
    if first.starts_with("GET /health ") {
        let v = if let Engine::Npu(n) = engine { json!({ "runtime": n.versions.0, "driver": n.versions.1 }) } else { Value::Null };
        return Ok(json!({ "ok": true, "engine": engine.name(), "on": if matches!(engine, Engine::Npu(_)) { "npu" } else { "cpu" }, "why": why, "versions": v }));
    }
    if !first.starts_with("POST /detect ") {
        bail!("use POST /detect with a JPEG, PNG or WebP picture");
    }
    if len == 0 || len > LIMIT {
        bail!("the picture must be smaller than 20 MB");
    }
    let mut b = vec![0; len];
    r.read_exact(&mut b)?;
    let mut d = image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format()?;
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(12000);
    lim.max_image_height = Some(12000);
    lim.max_alloc = Some(256 << 20);
    d.limits(lim);
    let img = d.decode()?.to_rgb8();
    let (f, ms) = match engine {
        Engine::Npu(n) => n.detect(&img)?,
        Engine::Cpu(c) => c.detect(&img)?,
    };
    Ok(json!({ "width": img.width(), "height": img.height(), "engine": engine.name(), "ms": (ms * 10.0).round() / 10.0, "objects": f.iter().map(Found::json).collect::<Vec<_>>() }))
}
fn head(r: &mut impl BufRead) -> Result<(String, usize)> {
    let (mut first, mut len, mut seen) = (String::new(), 0, 0);
    r.take(16 << 10).read_line(&mut first)?;
    loop {
        let mut l = String::new();
        if r.take(16 << 10).read_line(&mut l)? == 0 || seen > 100 {
            bail!("bad request");
        }
        seen += 1;
        if l.trim().is_empty() {
            return Ok((first, len));
        }
        if let Some((k, v)) = l.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse()?;
            }
        }
    }
}
