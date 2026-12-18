//! Your Radio Paradise account: sign-in, the saved login cookie, and song ratings.
//!
//! RP has no documented API for this; the calls follow its own players. `api/auth` answers a
//! good login with session cookies (`C_username`, `C_passwd` (a hash), `C_validated`), and
//! `{"status":"fail"}` otherwise. Only those cookies are kept, never the password.

use serde::Deserialize;
use std::path::PathBuf;
use std::process::Command;

const API: &str = "https://api.radioparadise.com/api";
const COOKIES: &[&str] = &["C_username", "C_passwd", "C_validated", "C_user_id", "PHPSESSID"];

#[derive(Debug, Clone)]
pub struct Account {
    pub username: String,
    /// Ready for a `Cookie:` header.
    pub cookie: String,
}

/// Why a call failed; `SignedOut` means the server no longer accepts the cookie.
#[derive(Debug)]
pub enum Error {
    SignedOut,
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::SignedOut => f.write_str("signed out"),
            Error::Other(e) => f.write_str(e),
        }
    }
}

fn other(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}

/// Percent-encodes everything except unreserved URL characters.
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn account_file() -> PathBuf {
    crate::meta::support_dir().join("account")
}

impl Account {
    pub fn load() -> Option<Account> {
        let text = std::fs::read_to_string(account_file()).ok()?;
        let (mut username, mut cookie) = (None, None);
        for line in text.lines() {
            match line.split_once('=') {
                Some(("username", v)) => username = Some(v.to_string()),
                Some(("cookie", v)) => cookie = Some(v.to_string()),
                _ => {}
            }
        }
        Some(Account { username: username?, cookie: cookie.filter(|c| !c.is_empty())? })
    }

    pub fn save(&self) {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let path = account_file();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path);
        if let Ok(mut f) = file {
            let _ = write!(f, "username={}\ncookie={}\n", self.username, self.cookie);
        }
    }

    pub fn clear() {
        let _ = std::fs::remove_file(account_file());
    }
}

/// Runs an AppleScript and returns its output; None if the user cancelled.
fn osascript(script: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("/usr/bin/osascript").arg("-e").arg(script).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
}

/// Asks for username and password in two small dialogs. Blocks: call it off the main thread.
pub fn ask_credentials() -> Option<(String, String)> {
    // Text goes in as arguments, never spliced into the script. No `tell` block: that would
    // need macOS Automation permission.
    const ASK: &str = r#"on run argv
        if item 2 of argv is "hidden" then
            set r to display dialog (item 1 of argv) default answer "" with title "Radio Paradise" with hidden answer
        else
            set r to display dialog (item 1 of argv) default answer "" with title "Radio Paradise"
        end if
        return text returned of r
    end run"#;
    let user = osascript(ASK, &["Sign in to rate songs.\n\nUsername or email:", "plain"])?;
    let user = user.trim().to_string();
    if user.is_empty() {
        return None;
    }
    let pass = osascript(ASK, &["Password:", "hidden"])?;
    Some((user, pass))
}

/// Shows a short message dialog. Blocks: call it off the main thread.
pub fn alert(message: &str) {
    const SHOW: &str = r#"on run argv
        display dialog (item 1 of argv) with title "Radio Paradise" buttons {"OK"} default button 1
    end run"#;
    let _ = osascript(SHOW, &[message]);
}

#[derive(Deserialize)]
struct AuthReply {
    #[serde(default)]
    status: String,
    #[serde(default)]
    username: String,
}

/// Picks the session cookies out of `Set-Cookie` headers, as one `Cookie:` value.
fn session_cookie<'a>(set_cookies: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut parts = Vec::new();
    for h in set_cookies {
        let Some((name, value)) = h.split(';').next().and_then(|kv| kv.trim().split_once('=')) else {
            continue;
        };
        if !COOKIES.contains(&name) {
            continue;
        }
        if value.is_empty() || value == "deleted" || (name == "C_username" && value == "anonymous") {
            return None;
        }
        parts.retain(|p: &String| !p.starts_with(&format!("{name}=")));
        parts.push(format!("{name}={value}"));
    }
    parts.iter().any(|p| p.starts_with("C_passwd=")).then(|| parts.join("; "))
}

pub fn login(user: &str, pass: &str) -> Result<Account, Error> {
    let url = format!("{API}/auth?username={}&passwd={}", url_encode(user), url_encode(pass));
    let resp = crate::player::HTTP.get(&url).call().map_err(other)?;
    let set_cookies: Vec<String> = resp
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok().map(str::to_string))
        .collect();
    let body = resp.into_body().read_to_string().map_err(other)?;
    let reply: AuthReply = serde_json::from_str(&body).map_err(other)?;
    let cookie = session_cookie(set_cookies.iter().map(String::as_str));
    match cookie {
        Some(cookie) if reply.status != "fail" => {
            let username = if reply.username.is_empty() { user.to_string() } else { reply.username };
            Ok(Account { username, cookie })
        }
        _ => Err(Error::Other("Wrong username or password.".into())),
    }
}

#[derive(Deserialize)]
struct RateReply {
    #[serde(default)]
    rating: serde_json::Value,
}

/// Rates a song 1–10; returns the rating the server stored.
pub fn rate(cookie: &str, song_id: u32, rating: u8) -> Result<u8, Error> {
    let url = format!("{API}/rating?song_id={song_id}&rating={rating}");
    let resp = crate::player::HTTP.get(&url).header("Cookie", cookie).call().map_err(|e| match e {
        ureq::Error::StatusCode(401 | 403) => Error::SignedOut,
        e => other(e),
    })?;
    let body = resp.into_body().read_to_string().map_err(other)?;
    let reply: RateReply = serde_json::from_str(&body).map_err(other)?;
    Ok(crate::meta::rating_value(&reply.rating).unwrap_or(rating))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_session_cookies() {
        let headers = [
            "PHPSESSID=abc; path=/",
            "C_username=nils; expires=Sat, 18-Dec-2027 12:00:00 GMT; path=/; domain=.radioparadise.com",
            "C_passwd=f00d; path=/",
            "C_validated=1; path=/",
            "tracking=x; path=/",
        ];
        assert_eq!(
            session_cookie(headers.into_iter()).as_deref(),
            Some("PHPSESSID=abc; C_username=nils; C_passwd=f00d; C_validated=1")
        );
    }

    #[test]
    fn rejects_failed_login_cookies() {
        let headers = ["C_username=anonymous; path=/", "C_passwd=deleted; path=/"];
        assert_eq!(session_cookie(headers.into_iter()), None);
        assert_eq!(session_cookie(std::iter::empty()), None);
    }

    #[test]
    fn encodes_url_parts() {
        assert_eq!(url_encode("a&b c+d#é"), "a%26b%20c%2Bd%23%C3%A9");
    }
}
