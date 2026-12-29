//! All matches are local. The only output is a fixed label, never a capture.
use regex::Regex;
use std::sync::LazyLock;

pub const TEXT: &str = "text";
pub const LINK: &str = "link";
pub const PERSONAL: &str = "personal";
pub const PASSWORD: &str = "password";
pub const MARKED: &str = "marked";
pub const PAIR: &str = "pair";
pub const TOKEN: &str = "token";
pub const OTP: &str = "otp";

pub fn guarded(kind: &str) -> bool {
    matches!(kind, PERSONAL | PASSWORD | PAIR | TOKEN | OTP | MARKED)
}

pub fn label(kind: &str) -> &str {
    match kind {
        TEXT => "文字",
        LINK => "链接",
        PERSONAL => "个人信息",
        PASSWORD => "疑似密码",
        MARKED => "密码",
        PAIR => "账号与密码",
        TOKEN => "密钥或令牌",
        OTP => "疑似验证码",
        "" => "位图",
        other => other.strip_prefix("code:").unwrap_or(other),
    }
}

// ASCII word boundaries also work next to Chinese text. Do not limit these scans to
// the preview or the language sample: a secret may be the last line.
static ONE_TIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:验证码|校验码|动态码|动态口令|一次性密码|(?:verification|security|login|one[- ]time) code|",
        r"(?-u:\b)otp(?-u:\b)|(?-u:\b)code is(?-u:\b))[^0-9\r\n]{0,24}",
        r"[0-9](?:[ -]?[0-9]){3,7}(?-u:\b)|[0-9]{4,8} (?:is (?:your|the) )?",
        r"(?:verification code|login code|otp|security code)"
    )).unwrap()
});

static PASSWORD_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:密码|口令|(?-u:\b)(?:password|passwd|pwd|passphrase|pin)(?-u:\b)|[_-]password)",
        r#"["']?[ \t]*(?:[:=：是为]|[ \t])[ \t]*[^\s,;，；]|(?-u:\b)pass[ \t]*[:=][ \t]*\S"#
    ))
    .unwrap()
});
static ACCOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:账号|帐号|账户|用户名|邮箱|手机号|(?-u:\b)(?:account|login|user(?:name)?|email)(?-u:\b))",
        r#"["']?[ \t]*[:=：是为][ \t]*[^\s,;，；]"#
    )).unwrap()
});
static TOKEN_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?-u:\b)(?:bearer|basic)[ \t]+[a-z0-9+/_.=-]{6,}|",
        r"(?:api[_ -]?key|token|secret|authorization|session[_-]?id|signature|cookie|密钥|令牌)",
        r#"["']?[ \t]*[:=：][ \t]*\S|-----BEGIN (?:[A-Z0-9]+ )?PRIVATE KEY-----|"#,
        r"(?-u:\b)(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-|AKIA)[a-z0-9_-]{12,}|",
        r"(?-u:\b)eyJ[\w-]+\.[\w-]+\.[\w-]+|://[^/\s@]+:[^/\s@]+@|otpauth://"
    ))
    .unwrap()
});
static CONTACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}|",
        r"(?:\+?86[- ]?)?1[3-9][0-9]{9}|[1-9][0-9]{16}[0-9x])$"
    ))
    .unwrap()
});
static USER_PASS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}|1[3-9][0-9]{9})[ \t\n:：|,]+\S{4,}$")
        .unwrap()
});

fn looks_like_password(s: &str) -> bool {
    if !(8..=256).contains(&s.len()) || !s.bytes().all(|c| c.is_ascii_graphic()) {
        return false;
    }
    let lower = s.bytes().any(|c| c.is_ascii_lowercase());
    let upper = s.bytes().any(|c| c.is_ascii_uppercase());
    let digit = s.bytes().any(|c| c.is_ascii_digit());
    let symbol = s.bytes().any(|c| b"!@#$%^&*?~+=".contains(&c));
    ((lower && upper && (digit || symbol)) || ((lower || upper) && symbol && digit))
        && !s.contains(['\\', '/', '(', ')', '{', '}', ';'])
}

pub fn classify(text: &str) -> &'static str {
    let s = text.trim();
    if ((4..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())) || ONE_TIME.is_match(s)
    {
        return OTP;
    }
    if TOKEN_FIELD.is_match(s) {
        return TOKEN;
    }
    if PASSWORD_FIELD.is_match(s) {
        return if ACCOUNT.is_match(s) { PAIR } else { PASSWORD };
    }
    if USER_PASS.is_match(s) {
        return PAIR;
    }
    let www = s.get(..4).is_some_and(|v| v.eq_ignore_ascii_case("www."));
    if (www || s.contains("://"))
        && !s.chars().any(char::is_whitespace)
        && let Ok(url) = if www {
            url::Url::parse(&format!("https://{s}"))
        } else {
            url::Url::parse(s)
        }
        && matches!(url.scheme(), "http" | "https" | "ftp")
        && url.host().is_some()
    {
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query_pairs().any(|(key, _)| {
                matches!(
                    key.to_ascii_lowercase().as_str(),
                    "key"
                        | "sig"
                        | "code"
                        | "password"
                        | "access_token"
                        | "token"
                        | "api_key"
                        | "secret"
                )
            })
        {
            return TOKEN;
        }
        return LINK;
    }
    if CONTACT.is_match(s) || ACCOUNT.is_match(s) {
        return PERSONAL;
    }
    if let Some((name, value)) = s.split_once([':', '：', '\n', '\t'])
        && !name.is_empty()
        && name.len() <= 128
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "._-".contains(c))
        && looks_like_password(value.trim())
    {
        return PAIR;
    }
    if looks_like_password(s) {
        return PASSWORD;
    }
    language(&s[..s.floor_char_boundary(s.len().min(8192))])
}

fn language(s: &str) -> &'static str {
    if s.starts_with(['{', '['])
        && s.ends_with(['}', ']'])
        && serde_json::from_str::<serde::de::IgnoredAny>(s).is_ok()
    {
        return "code:JSON";
    }
    let starts = |prefix: &str| {
        s.lines()
            .take(100)
            .any(|l| l.trim_start().starts_with(prefix))
    };
    if s.starts_with("<?php") {
        "code:PHP"
    } else if s.starts_with("<!DOCTYPE html")
        || s.starts_with("<html")
        || s.starts_with("<div ")
        || s.starts_with("<div>")
    {
        "code:HTML"
    } else if s.starts_with("<?xml") {
        "code:XML"
    } else if s.starts_with("#!") && s.lines().next().is_some_and(|l| l.ends_with("sh")) {
        "code:Shell"
    } else if s.contains("fn ") && s.contains('(') && s.contains('{')
        || s.contains("println!(")
        || starts("use std::")
    {
        "code:Rust"
    } else if starts("package ") && (starts("func ") || starts("import ("))
        || starts("func ") && s.contains('{')
    {
        "code:Go"
    } else if s.contains("std::") || starts("#include <iostream>") {
        "code:C++"
    } else if starts("#include ") || starts("int main(") {
        "code:C"
    } else if starts("using System") || s.contains("Console.WriteLine(") {
        "code:C#"
    } else if s.contains("public static void main(")
        || s.contains("System.out.")
        || starts("public class ")
    {
        "code:Java"
    } else if (starts("def ") || starts("async def ")) && s.contains("):")
        || starts("print(")
        || starts("from ") && s.contains(" import ")
        || s.contains("__name__ ==")
    {
        "code:Python"
    } else if (starts("interface ") || starts("export interface ")) && s.contains('{')
        || [": string", ": number", ": boolean"]
            .iter()
            .any(|v| s.contains(v))
            && (s.contains("const ") || s.contains("function ") || s.contains("let "))
    {
        "code:TypeScript"
    } else if s.contains("console.log(")
        || s.contains("function ") && s.contains('{')
        || (starts("const ") || starts("let ") || starts("var "))
            && s.contains('=')
            && (s.contains(';') || s.contains("=>"))
    {
        "code:JavaScript"
    } else if starts("Write-Host ") || starts("Get-ChildItem ") || starts("Write-Output ") {
        "code:PowerShell"
    } else if s.contains('{') && s.contains('}') && s.contains(": ") && s.contains(';') {
        "code:CSS"
    } else {
        let sql = s.to_ascii_lowercase();
        if sql.starts_with("select ")
            && (sql.contains(" from ") || sql.contains("\nfrom ") || sql.ends_with(';'))
            || sql.starts_with("insert into ")
            || sql.starts_with("create table ")
            || sql.starts_with("update ") && sql.contains(" set ")
            || sql.starts_with("delete from ")
        {
            "code:SQL"
        } else {
            TEXT
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_do_not_override_protection() {
        for (sample, expected) in [
            ("https://example.org/path?lang=zh", LINK),
            ("http://localhost:3000", LINK),
            ("www.example.org/path", LINK),
            ("DT-00000123", TEXT),
            ("demo:Demo!1234", PAIR),
            ("See https://example.org", TEXT),
            ("https://example.org/?token=synthetic", TOKEN),
            ("https://sample:demo@example.org", TOKEN),
            ("fn main() { println!(\"hi\"); }", "code:Rust"),
            ("def test():\n    return 1", "code:Python"),
            ("console.log('hi')", "code:JavaScript"),
            ("const x: number = 42;", "code:TypeScript"),
            ("SELECT * FROM items", "code:SQL"),
            (r#"{"test":1}"#, "code:JSON"),
            (r#"{"username":"sample","password":"example"}"#, PAIR),
            ("账号：示例\n密码：仅测试", PAIR),
            ("person@example.org:demo1234", PAIR),
            ("person@example.org", PERSONAL),
            ("13800000000", PERSONAL),
            ("Demo!1234", PASSWORD),
            ("Simple!Example", PASSWORD),
            ("API_KEY=example", TOKEN),
            ("Bearer exampleToken", TOKEN),
            ("【示例】验证码是 345678，请保密", OTP),
            ("852104 is your verification code", OTP),
            ("012345", OTP),
            ("订单号 123456", TEXT),
            ("明天讨论密码保护", TEXT),
        ] {
            assert_eq!(classify(sample), expected, "{sample}");
        }
        let suffix = "\npassword: demo";
        let body = "x".repeat(crate::store::MAX_TEXT - suffix.len()) + suffix;
        assert_eq!(classify(&body), PASSWORD);
    }
}
