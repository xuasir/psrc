//! 启动参数及特殊加密，依据 docs/protocol/senkusha.md。
use crate::{Result, TakionError, TakionVersion};
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_crypto::SessionCipher;
use serde_json::{json, Value};
use std::time::Duration;
use zeroize::Zeroizing;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
    HevcHdr,
}
#[derive(Debug, Clone)]
pub struct VideoOptions {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
}
impl Default for VideoOptions {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 15000,
        }
    }
}
impl VideoOptions {
    pub fn validate(&self) -> Result<()> {
        if self.width == 0
            || self.width > 7680
            || self.height == 0
            || self.height > 4320
            || !(1..=120).contains(&self.fps)
            || self.bitrate_kbps == 0
            || self.bitrate_kbps > 500_000
        {
            return Err(TakionError::InvalidConfig("视频参数"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub version: TakionVersion,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub mtu_in: u32,
    pub mtu_out: u32,
    pub rtt: Duration,
    pub codec: VideoCodec,
    pub dualsense: bool,
}
impl LaunchOptions {
    pub fn validate(&self) -> Result<()> {
        if self.version == TakionVersion::Probe
            || self.width == 0
            || self.width > 7680
            || self.height == 0
            || self.height > 4320
            || !(1..=120).contains(&self.fps)
            || self.bitrate_kbps == 0
            || self.bitrate_kbps > 500_000
            || !(576..=65_535).contains(&self.mtu_in)
            || !(576..=65_535).contains(&self.mtu_out)
            || self.rtt > Duration::from_secs(60)
            || (self.version == TakionVersion::Ps4 && self.codec != VideoCodec::H264)
        {
            return Err(TakionError::InvalidConfig("媒体启动参数"));
        }
        Ok(())
    }
    pub fn json(&self, handshake: &[u8; 16]) -> Result<Value> {
        self.validate()?;
        let mut value = json!({"sessionId":"sessionId4321","streamResolutions":[{"resolution":{"width":self.width,"height":self.height},"maxFps":self.fps,"score":10}],"network":{"bwKbpsSent":self.bitrate_kbps,"bwLoss":0.001,"mtu":self.mtu_in,"rtt":self.rtt.as_millis() as u32,"ports":[53,2053]},"slotId":1,"appSpecification":{"minFps":30,"minBandwidth":0,"extTitleId":"ps3","version":1,"timeLimit":1,"startTimeout":100,"afkTimeout":100,"afkTimeoutDisconnect":100},"konan":{"ps3AccessToken":"accessToken","ps3RefreshToken":"refreshToken"},"requestGameSpecification":{"model":"bravia_tv","platform":"android","audioChannels":"5.1","language":"sp","acceptButton":"X","connectedControllers":["xinput","ds3","ds4"],"yuvCoefficient":"bt601","videoEncoderProfile":"hw4.1","audioEncoderProfile":"audio1"},"userProfile":{"onlineId":"psnId","npId":"npId","region":"US","languagesUsed":["en","jp"]},"handshakeKey":STANDARD.encode(handshake)});
        if self.version == TakionVersion::Ps5 {
            value["requestGameSpecification"]["adaptiveStreamMode"] = json!("resize");
            value["videoCodec"] = json!(if self.codec == VideoCodec::H264 {
                "avc"
            } else {
                "hevc"
            });
            value["dynamicRange"] = json!(if self.codec == VideoCodec::HevcHdr {
                "HDR"
            } else {
                "SDR"
            });
        }
        Ok(value)
    }
    pub fn encrypted_spec(
        &self,
        handshake: &[u8; 16],
        cipher: &SessionCipher,
    ) -> Result<Zeroizing<String>> {
        let value = self.json(handshake)?;
        let mut plain = Zeroizing::new(
            serde_json::to_vec(&value)
                .map_err(|_| TakionError::InvalidConfig("LaunchSpec JSON"))?,
        );
        plain.push(0);
        let zero = Zeroizing::new(vec![0; plain.len()]);
        let mut encoded = Zeroizing::new(cipher.encrypt(0, &zero));
        for (c, p) in encoded.iter_mut().zip(plain.iter()) {
            *c ^= *p;
        }
        Ok(Zeroizing::new(STANDARD.encode(&*encoded)))
    }
    pub fn datagram_limit(&self) -> usize {
        (self.mtu_in.min(self.mtu_out) as usize).saturating_sub(50)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub channels: u8,
    pub bits: u8,
    pub rate: u32,
    pub frame_samples: u32,
    pub layout: u32,
}
impl AudioFormat {
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() != 14 {
            return Err(TakionError::InvalidPacket("音频 header 长度"));
        }
        let f = Self {
            channels: b[0],
            bits: b[1],
            rate: u32::from_be_bytes(b[2..6].try_into().unwrap()),
            frame_samples: u32::from_be_bytes(b[6..10].try_into().unwrap()),
            layout: u32::from_be_bytes(b[10..14].try_into().unwrap()),
        };
        if f.channels == 0
            || f.channels > 8
            || !matches!(f.bits, 16 | 24 | 32)
            || f.rate == 0
            || f.rate > 192_000
            || f.frame_samples == 0
            || f.frame_samples > 19_200
        {
            return Err(TakionError::InvalidPacket("音频格式范围"));
        }
        Ok(f)
    }
}
