//! Framed stdout keeps binary output separate from the test's exit code.
//! Stderr is inherited. EOF, including an SSH disconnect, never means success.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{Read, Write};

pub const PROTOCOL: &str = "ash-cloud-test/1";
const MAX_FRAME: usize = 64 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Hello {
    pub protocol: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub git: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub tree: String,
    pub bytes: u64,
    pub command: Vec<String>,
}

fn write_frame(writer: &mut impl Write, data: &[u8]) -> Result<()> {
    ensure!(data.len() <= MAX_FRAME, "Remote frame too large");
    writer.write_all(&(data.len() as u32).to_be_bytes())?;
    writer.write_all(data)?;
    writer.flush()?;
    Ok(())
}

fn read_frame(reader: &mut impl Read) -> Result<Vec<u8>> {
    let mut size = [0; 4];
    reader.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size) as usize;
    ensure!(size <= MAX_FRAME, "Invalid remote frame size");
    let mut data = vec![0; size];
    reader.read_exact(&mut data)?;
    Ok(data)
}

pub fn write_json(writer: &mut impl Write, data: &impl Serialize) -> Result<()> {
    write_frame(writer, &serde_json::to_vec(data)?)
}

pub fn read_json<T: DeserializeOwned>(reader: &mut impl Read) -> Result<T> {
    Ok(serde_json::from_slice(&read_frame(reader)?)?)
}

pub fn stream(mut source: impl Read, writer: &mut impl Write) -> Result<()> {
    let mut buf = [0; 16 * 1024];
    loop {
        let n = source.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        write_frame(writer, &buf[..n])?;
    }
}

pub fn finish(writer: &mut impl Write, code: i32) -> Result<()> {
    writer.write_all(&[0; 4])?;
    writer.write_all(&code.to_be_bytes())?;
    writer.flush()?;
    Ok(())
}

pub fn read_result(reader: &mut impl Read, stdout: &mut impl Write) -> Result<i32> {
    loop {
        let data = read_frame(reader)?;
        if data.is_empty() {
            let mut code = [0; 4];
            reader.read_exact(&mut code)?;
            return Ok(i32::from_be_bytes(code));
        }
        stdout.write_all(&data)?;
        stdout.flush()?;
    }
}
