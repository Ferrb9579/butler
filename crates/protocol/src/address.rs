use crate::{PATH, alerts};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};
use url::Url;

/// Where a server is, as a WebSocket address.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Address(Url);

#[derive(Debug, thiserror::Error)]
pub enum AddressError {
    #[error("Type the server's address, for example my-server:4100.")]
    Unreadable,
    #[error("Leave the user name and password out of the address.")]
    Credentials,
}

pub const PORT: u16 = 4100;

impl Address {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Where the same server tells alerts.
    pub fn for_alerts(&self) -> Url {
        let mut url = self.0.clone();
        url.set_path(alerts::PATH);
        url
    }
}

impl FromStr for Address {
    type Err = AddressError;

    /// Takes `my-server`, `my-server:4100` and `https://my-server.example`.
    fn from_str(typed: &str) -> Result<Self, AddressError> {
        let typed = typed.trim();
        let (scheme, rest, plain) = match typed.split_once("://") {
            Some(("http" | "ws", rest)) => ("ws", rest, true),
            Some(("https" | "wss", rest)) => ("wss", rest, false),
            Some(_) => return Err(AddressError::Unreadable),
            None => ("ws", typed, true),
        };
        let mut url =
            Url::parse(&format!("{scheme}://{rest}")).map_err(|_| AddressError::Unreadable)?;
        if url.host_str().is_none_or(str::is_empty) {
            return Err(AddressError::Unreadable);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(AddressError::Credentials);
        }
        if plain && url.port().is_none() {
            url.set_port(Some(PORT))
                .map_err(|()| AddressError::Unreadable)?;
        }
        url.set_path(PATH);
        url.set_query(None);
        url.set_fragment(None);
        Ok(Self(url))
    }
}

impl TryFrom<String> for Address {
    type Error = AddressError;

    fn try_from(text: String) -> Result<Self, AddressError> {
        text.parse()
    }
}

impl From<Address> for String {
    fn from(address: Address) -> Self {
        address.0.into()
    }
}

/// The host and port alone, as a person would type them.
impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.host_str().unwrap_or_default())?;
        match self.0.port() {
            Some(port) => write!(f, ":{port}"),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_read_as_people_type_them() {
        for (typed, full, short) in [
            ("home", "ws://home:4100/v1/connect", "home:4100"),
            (
                " 100.64.0.7:9 ",
                "ws://100.64.0.7:9/v1/connect",
                "100.64.0.7:9",
            ),
            ("[::1]:4100", "ws://[::1]:4100/v1/connect", "[::1]:4100"),
            (
                "https://a.ts.net/x?y",
                "wss://a.ts.net/v1/connect",
                "a.ts.net",
            ),
            (
                "ws://home:4100/v1/connect",
                "ws://home:4100/v1/connect",
                "home:4100",
            ),
        ] {
            let address: Address = typed.parse().unwrap();
            assert_eq!((address.as_str(), &*address.to_string()), (full, short));
        }
        for wrong in ["", "ftp://a", "a b", "me:secret@home"] {
            assert!(wrong.parse::<Address>().is_err(), "{wrong}");
        }
    }
}
