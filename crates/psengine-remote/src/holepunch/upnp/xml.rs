//! 有界设备/SOAP XML读取；规格见 docs/protocol/holepunch.md。
use crate::{RemoteError, Result};
use quick_xml::{events::Event, name::ResolveResult, NsReader};
const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";
#[cfg(test)]
mod tests;
#[derive(Debug)]
pub(super) struct Node {
    pub name: String,
    pub text: String,
    pub parent: Option<usize>,
    pub namespace: Option<String>,
}
pub(super) fn parse(bytes: &[u8]) -> Result<Vec<Node>> {
    if bytes.len() > 65536 {
        return Err(RemoteError::ReceiveWindow);
    }
    let mut reader = NsReader::from_reader(bytes);
    let mut nodes: Vec<Node> = Vec::new();
    let mut stack = Vec::new();
    loop {
        let (namespace, event) = reader
            .read_resolved_event()
            .map_err(|_| RemoteError::Invalid("UPnP XML"))?;
        match event {
            Event::Start(ref tag) | Event::Empty(ref tag) => {
                if nodes.len() >= 1024 || stack.len() >= 32 {
                    return Err(RemoteError::ReceiveWindow);
                }
                let name = String::from_utf8(tag.local_name().as_ref().to_vec())
                    .map_err(|_| RemoteError::Invalid("XML名称"))?;
                let index = nodes.len();
                let namespace = match namespace {
                    ResolveResult::Unbound => None,
                    ResolveResult::Bound(value) => Some(
                        std::str::from_utf8(value.as_ref())
                            .map_err(|_| RemoteError::Invalid("XML命名空间"))?
                            .to_owned(),
                    ),
                    ResolveResult::Unknown(_) => return Err(RemoteError::Invalid("XML未知前缀")),
                };
                nodes.push(Node {
                    name,
                    text: String::new(),
                    parent: stack.last().copied(),
                    namespace,
                });
                if matches!(event, Event::Start(_)) {
                    stack.push(index);
                }
            }
            Event::End(_) => {
                if stack.pop().is_none() {
                    return Err(RemoteError::Invalid("XML边界"));
                }
            }
            Event::Text(value) => {
                let text = value
                    .decode()
                    .map_err(|_| RemoteError::Invalid("XML文本"))?;
                if let Some(index) = stack.last() {
                    nodes[*index].text.push_str(&text);
                } else if !text
                    .bytes()
                    .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                {
                    return Err(RemoteError::Invalid("XML根外文本"));
                }
            }
            Event::CData(value) => {
                if let Some(index) = stack.last() {
                    nodes[*index].text.push_str(
                        &value
                            .decode()
                            .map_err(|_| RemoteError::Invalid("XML文本"))?,
                    );
                } else {
                    return Err(RemoteError::Invalid("XML根外CDATA"));
                }
            }
            Event::GeneralRef(value) => {
                let text = if let Some(character) = value
                    .resolve_char_ref()
                    .map_err(|_| RemoteError::Invalid("XML字符"))?
                {
                    character.to_string()
                } else {
                    quick_xml::escape::resolve_xml_entity(
                        &value
                            .decode()
                            .map_err(|_| RemoteError::Invalid("XML实体"))?,
                    )
                    .ok_or(RemoteError::Invalid("XML实体"))?
                    .into()
                };
                if let Some(index) = stack.last() {
                    nodes[*index].text.push_str(&text);
                } else {
                    return Err(RemoteError::Invalid("XML实体位置"));
                }
            }
            Event::DocType(_) => return Err(RemoteError::Invalid("XML文档类型")),
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() || nodes.iter().filter(|n| n.parent.is_none()).count() != 1 {
        return Err(RemoteError::Invalid("XML根节点"));
    }
    Ok(nodes)
}
pub(super) fn child<'a>(nodes: &'a [Node], parent: usize, name: &str) -> Result<&'a str> {
    let index = child_index(nodes, parent, name)?;
    if nodes.iter().any(|n| n.parent == Some(index)) {
        return Err(RemoteError::Invalid("UPnP XML字段嵌套"));
    }
    Ok(nodes[index].text.trim())
}
fn child_index(nodes: &[Node], parent: usize, name: &str) -> Result<usize> {
    let mut matches = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.parent == Some(parent) && n.name == name);
    let first = matches.next().ok_or(RemoteError::Invalid("UPnP XML字段"))?;
    if matches.next().is_some() {
        return Err(RemoteError::Invalid("UPnP XML重复字段"));
    }
    Ok(first.0)
}
pub(super) struct SoapResponse {
    nodes: Vec<Node>,
    action: usize,
}
impl SoapResponse {
    pub fn field(&self, name: &str) -> Result<&str> {
        child(&self.nodes, self.action, name)
    }
}
pub(super) fn soap_response(bytes: &[u8], action: &str, service: &str) -> Result<SoapResponse> {
    let nodes = parse(bytes)?;
    if nodes[0].name != "Envelope" || nodes[0].namespace.as_deref() != Some(SOAP) {
        return Err(RemoteError::Invalid("UPnP SOAP Envelope"));
    }
    let body = child_index(&nodes, 0, "Body")?;
    if nodes[body].namespace.as_deref() != Some(SOAP) || !nodes[body].text.trim().is_empty() {
        return Err(RemoteError::Invalid("UPnP SOAP Body"));
    }
    let mut children = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.parent == Some(body));
    let (index, response) = children
        .next()
        .ok_or(RemoteError::Invalid("UPnP SOAP回应"))?;
    if children.next().is_some() {
        return Err(RemoteError::Invalid("UPnP SOAP重复回应"));
    }
    // SOAP Header、其他动作及嵌套同名字段各自保持独立作用域。
    if response.name == "Fault" && response.namespace.as_deref() == Some(SOAP) {
        let detail = child_index(&nodes, index, "detail")?;
        let error = child_index(&nodes, detail, "UPnPError")?;
        if nodes[error].namespace.as_deref() != Some("urn:schemas-upnp-org:control-1-0") {
            return Err(RemoteError::Invalid("UPnP错误命名空间"));
        }
        let code = child(&nodes, error, "errorCode")?
            .parse()
            .map_err(|_| RemoteError::Invalid("UPnP错误码"))?;
        return Err(RemoteError::Gateway(code));
    }
    if response.name != format!("{action}Response")
        || response.namespace.as_deref() != Some(service)
    {
        return Err(RemoteError::Invalid("UPnP回应动作"));
    }
    Ok(SoapResponse {
        nodes,
        action: index,
    })
}
