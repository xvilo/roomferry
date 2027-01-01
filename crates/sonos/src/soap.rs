use crate::{Error, Result};

#[derive(Clone, Copy)]
pub enum Service {
    ZoneGroupTopology,
    AvTransport,
    GroupRenderingControl,
    RenderingControl,
}

impl Service {
    fn path(self) -> &'static str {
        match self {
            Service::ZoneGroupTopology => "/ZoneGroupTopology/Control",
            Service::AvTransport => "/MediaRenderer/AVTransport/Control",
            Service::GroupRenderingControl => "/MediaRenderer/GroupRenderingControl/Control",
            Service::RenderingControl => "/MediaRenderer/RenderingControl/Control",
        }
    }

    fn urn(self) -> &'static str {
        match self {
            Service::ZoneGroupTopology => "urn:schemas-upnp-org:service:ZoneGroupTopology:1",
            Service::AvTransport => "urn:schemas-upnp-org:service:AVTransport:1",
            Service::GroupRenderingControl => {
                "urn:schemas-upnp-org:service:GroupRenderingControl:1"
            }
            Service::RenderingControl => "urn:schemas-upnp-org:service:RenderingControl:1",
        }
    }
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Values returned by a UPnP action, by argument name.
pub struct Reply(Vec<(String, String)>);

impl Reply {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

pub fn call(
    agent: &ureq::Agent,
    host: &str,
    service: Service,
    action: &str,
    args: &[(&str, &str)],
) -> Result<Reply> {
    let urn = service.urn();
    let args: String = args
        .iter()
        .map(|(k, v)| format!("<{k}>{}</{k}>", escape(v)))
        .collect();
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{urn}\">{args}</u:{action}></s:Body></s:Envelope>"
    );
    let mut response = agent
        .post(format!("http://{host}{}", service.path()))
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", format!("\"{urn}#{action}\""))
        .send(&body)?;
    let status = response.status().as_u16();
    if matches!(status, 401 | 403) {
        return Err(Error::LoginRequired);
    }
    let text = response.body_mut().read_to_string()?;
    parse(action, status, &text)
}

fn parse(action: &str, status: u16, text: &str) -> Result<Reply> {
    let doc = roxmltree::Document::parse(text)
        .map_err(|e| Error::Protocol(format!("{action}: HTTP {status}, {e}")))?;
    if status != 200 {
        let code = doc
            .descendants()
            .find(|n| n.tag_name().name() == "errorCode")
            .and_then(|n| n.text()?.trim().parse().ok())
            .unwrap_or(status as u32);
        return Err(Error::Upnp {
            action: action.into(),
            code,
        });
    }
    let wanted = format!("{action}Response");
    let node = doc
        .descendants()
        .find(|n| n.tag_name().name() == wanted)
        .ok_or_else(|| Error::Protocol(format!("{action}: empty reply")))?;
    Ok(Reply(
        node.children()
            .filter(|n| n.is_element())
            .map(|n| {
                (
                    n.tag_name().name().to_owned(),
                    n.text().unwrap_or("").to_owned(),
                )
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_upnp_error_code() {
        let fault = "<s:Envelope xmlns:s=\"x\"><s:Body><s:Fault><detail><UPnPError xmlns=\"y\"><errorCode>701</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>";
        assert!(matches!(
            parse("Play", 500, fault),
            Err(Error::Upnp { code: 701, .. })
        ));
    }
}
