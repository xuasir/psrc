//! 探测命令字段，依据 docs/protocol/senkusha.md。
use super::fields::{Encoder, Fields};
use crate::{Result, TakionError};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MtuCommand {
    pub id: u32,
    pub requested: u32,
    pub sent: Option<u32>,
    pub count: Option<u32>,
    pub delay: Option<u32>,
    pub delta: Option<u32>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct BandwidthCommand {
    pub id: u32,
    pub time: u32,
    pub bandwidth: Option<u32>,
    pub fps: Option<u32>,
    pub mtu: Option<u32>,
    pub nalu_count: Option<u32>,
    pub total_sent: Option<u32>,
    pub upstream: Option<bool>,
    pub loss: Option<f64>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientMtuCommand {
    pub id: u32,
    pub requested: u32,
    pub enabled: bool,
    pub downstream: Option<u32>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum SenkushaCommand {
    Echo(bool),
    Mtu(MtuCommand),
    Bandwidth(BandwidthCommand),
    ClientMtu(ClientMtuCommand),
}
pub(super) fn encode(c: &SenkushaCommand) -> Result<Encoder> {
    let mut root = Encoder::default();
    let mut p = Encoder::default();
    let (command, field) = match c {
        SenkushaCommand::Echo(enabled) => {
            p.boolean(1, *enabled);
            (0, 2)
        }
        SenkushaCommand::Mtu(m) => {
            p.uint(1, m.id);
            p.uint(2, m.requested);
            p.opt_uint(3, m.sent);
            p.opt_uint(4, m.count);
            p.opt_uint(5, m.delay);
            p.opt_uint(6, m.delta);
            (1, 3)
        }
        SenkushaCommand::Bandwidth(m) => {
            p.uint(1, m.id);
            p.uint(2, m.time);
            p.opt_uint(3, m.bandwidth);
            p.opt_uint(4, m.fps);
            p.opt_uint(5, m.mtu);
            p.opt_uint(6, m.nalu_count);
            p.opt_uint(7, m.total_sent);
            p.opt_bool(8, m.upstream);
            if let Some(loss) = m.loss {
                p.double(9, loss)?;
            }
            (3, 4)
        }
        SenkushaCommand::ClientMtu(m) => {
            p.uint(1, m.id);
            p.uint(2, m.requested);
            p.boolean(3, m.enabled);
            p.opt_uint(4, m.downstream);
            (4, 5)
        }
    };
    root.uint(1, command);
    root.bytes(field, &p.finish()?);
    Ok(root)
}
pub(super) fn decode(root: &Fields<'_>) -> Result<SenkushaCommand> {
    let c = root.required(1)?;
    let field = match c {
        0 => 2,
        1 => 3,
        3 => 4,
        4 => 5,
        _ => return Err(TakionError::InvalidPacket("Senkusha command")),
    };
    let p = Fields::parse(root.required_bytes(field)?)?;
    Ok(match c {
        0 => SenkushaCommand::Echo(p.required_bool(1)?),
        1 => SenkushaCommand::Mtu(MtuCommand {
            id: p.required(1)?,
            requested: p.required(2)?,
            sent: p.uint(3)?,
            count: p.uint(4)?,
            delay: p.uint(5)?,
            delta: p.uint(6)?,
        }),
        3 => SenkushaCommand::Bandwidth(BandwidthCommand {
            id: p.required(1)?,
            time: p.required(2)?,
            bandwidth: p.uint(3)?,
            fps: p.uint(4)?,
            mtu: p.uint(5)?,
            nalu_count: p.uint(6)?,
            total_sent: p.uint(7)?,
            upstream: p.boolean(8)?,
            loss: p.double(9)?,
        }),
        _ => SenkushaCommand::ClientMtu(ClientMtuCommand {
            id: p.required(1)?,
            requested: p.required(2)?,
            enabled: p.required_bool(3)?,
            downstream: p.uint(4)?,
        }),
    })
}
