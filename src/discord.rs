//! Minimal client for Discord's local RPC: https://docs.discord.com/developers/topics/rpc

use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::PeekNamedPipe;

/// Public ID of the Discord application the status is sent through.
const CLIENT_ID: &str = "1585320306157818119";
const TIMEOUT: Duration = Duration::from_secs(5);

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

pub struct Discord {
    pipe: File,
    nonce: u64,
    pub user_id: String,
}

impl Discord {
    pub fn connect() -> Result<Self, String> {
        let mut error = "Podcast is playing, but Discord isn't running".to_string();
        for i in 0..10 {
            let Ok(pipe) = OpenOptions::new()
                .read(true)
                .write(true)
                .open(format!(r"\\.\pipe\discord-ipc-{i}"))
            else {
                continue;
            };
            let mut discord = Discord {
                pipe,
                nonce: 0,
                user_id: String::new(),
            };
            let ready = discord
                .send(OP_HANDSHAKE, &json!({ "v": 1, "client_id": CLIENT_ID }))
                .and_then(|_| discord.wait_for(|m| m["evt"] == "READY"));
            match ready {
                Ok(ready) => {
                    discord.user_id = ready["data"]["user"]["id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    return Ok(discord);
                }
                Err(e) => error = e,
            }
        }
        Err(error)
    }

    /// Null clears the status. Returns the activity as Discord stored it.
    pub fn set_activity(&mut self, activity: Value) -> Result<Value, String> {
        self.nonce += 1;
        let nonce = self.nonce.to_string();
        let args = json!({ "pid": std::process::id(), "activity": activity });
        self.send(
            OP_FRAME,
            &json!({ "cmd": "SET_ACTIVITY", "nonce": nonce, "args": args }),
        )?;
        let reply = self.wait_for(|m| m["nonce"] == nonce.as_str())?;
        if reply["evt"] == "ERROR" {
            return Err(format!(
                "Discord: {}",
                reply["data"]["message"]
                    .as_str()
                    .unwrap_or("status rejected")
            ));
        }
        Ok(reply["data"].clone())
    }

    pub fn alive(&self) -> bool {
        self.available().is_ok()
    }

    fn available(&self) -> Result<u32, String> {
        let mut n = 0;
        unsafe {
            PeekNamedPipe(
                HANDLE(self.pipe.as_raw_handle()),
                None,
                0,
                None,
                Some(&mut n),
                None,
            )
        }
        .map_err(|_| "Discord disconnected")?;
        Ok(n)
    }

    /// A frame is an opcode and a length, both little-endian u32, followed by JSON.
    fn send(&mut self, op: u32, payload: &Value) -> Result<(), String> {
        let body = payload.to_string();
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(body.as_bytes());
        self.pipe
            .write_all(&frame)
            .map_err(|e| format!("Discord: {e}"))
    }

    fn wait_for(&mut self, wanted: impl Fn(&Value) -> bool) -> Result<Value, String> {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            while self.available()? < 8 {
                if Instant::now() > deadline {
                    return Err("Discord isn't responding".into());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let (op, msg) = self.receive().map_err(|e| format!("Discord: {e}"))?;
            match op {
                OP_CLOSE => {
                    return Err(format!(
                        "Discord: {}",
                        msg["message"].as_str().unwrap_or("connection closed")
                    ));
                }
                OP_PING => self.send(OP_PONG, &msg)?,
                _ if wanted(&msg) => return Ok(msg),
                _ => {}
            }
        }
    }

    fn receive(&mut self) -> std::io::Result<(u32, Value)> {
        let (mut op, mut len) = ([0; 4], [0; 4]);
        self.pipe.read_exact(&mut op)?;
        self.pipe.read_exact(&mut len)?;
        let len = u32::from_le_bytes(len);
        if len > 1 << 20 {
            return Err(std::io::Error::other("oversized reply"));
        }
        let mut body = vec![0; len as usize];
        self.pipe.read_exact(&mut body)?;
        Ok((
            u32::from_le_bytes(op),
            serde_json::from_slice(&body).unwrap_or_default(),
        ))
    }
}
