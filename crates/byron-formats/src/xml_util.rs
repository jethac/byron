//! Minimal dependency-free XML parser & serializer shared by DOCX, Scrivener
//! `.scrivx`, and yWriter `.yw7` interchange modules.

use anyhow::{bail, Result};

/// A child inside an XML element: either a nested element or decoded text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum XmlChild {
    Element(XmlElement),
    Text(String),
}

/// One parsed XML element with tag name, attributes, and ordered children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct XmlElement {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<XmlChild>,
}

impl XmlElement {
    /// Local name without XML namespace prefix (`w:p` -> `p`).
    pub(crate) fn local_name(&self) -> &str {
        self.tag
            .rsplit_once(':')
            .map(|(_, l)| l)
            .unwrap_or(&self.tag)
    }

    /// Look up an attribute by exact name or local name.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name || k.rsplit_once(':').map(|(_, l)| l == name).unwrap_or(false))
            .map(|(_, v)| v.as_str())
    }

    /// Iterate direct child elements.
    pub(crate) fn child_elements(&self) -> impl Iterator<Item = &XmlElement> {
        self.children.iter().filter_map(|c| match c {
            XmlChild::Element(e) => Some(e),
            XmlChild::Text(_) => None,
        })
    }

    /// First direct child element whose tag or local name matches `name`.
    pub(crate) fn find_child(&self, name: &str) -> Option<&XmlElement> {
        self.child_elements()
            .find(|e| e.tag == name || e.local_name() == name)
    }

    /// All direct child elements whose tag or local name matches `name`.
    pub(crate) fn find_children<'a>(
        &'a self,
        name: &'a str,
    ) -> impl Iterator<Item = &'a XmlElement> {
        self.child_elements()
            .filter(move |e| e.tag == name || e.local_name() == name)
    }

    /// Concatenated text of all descendants.
    pub(crate) fn text_content(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        for c in &self.children {
            match c {
                XmlChild::Text(t) => out.push_str(t),
                XmlChild::Element(e) => e.collect_text(out),
            }
        }
    }

    /// Direct text content of a named child element, if present.
    pub(crate) fn child_text(&self, name: &str) -> Option<String> {
        self.find_child(name).map(XmlElement::text_content)
    }
}

const MAX_XML_DEPTH: usize = 256;

/// Parse an XML document string into its root [`XmlElement`].
pub(crate) fn parse_xml(input: &str) -> Result<XmlElement> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut parser = Parser { s: input, pos: 0 };
    parser.skip_prolog()?;
    parser.parse_element(0)
}

struct Parser<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.pos..]
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.rest().chars().next() {
            if c.is_whitespace() {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
    }

    fn skip_prolog(&mut self) -> Result<()> {
        loop {
            self.skip_ws();
            let r = self.rest();
            if r.starts_with("<?") {
                let end = r
                    .find("?>")
                    .ok_or_else(|| anyhow::anyhow!("unterminated XML processing instruction"))?;
                self.pos += end + 2;
            } else if r.starts_with("<!--") {
                let end = r
                    .find("-->")
                    .ok_or_else(|| anyhow::anyhow!("unterminated XML comment"))?;
                self.pos += end + 3;
            } else if r.starts_with("<!DOCTYPE") || r.starts_with("<!doctype") {
                // Skip simple DOCTYPE (including optional internal subset [...]).
                self.pos += 9;
                let mut in_bracket = false;
                while let Some(c) = self.rest().chars().next() {
                    self.pos += c.len_utf8();
                    if c == '[' {
                        in_bracket = true;
                    } else if c == ']' {
                        in_bracket = false;
                    } else if c == '>' && !in_bracket {
                        break;
                    }
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    fn parse_element(&mut self, depth: usize) -> Result<XmlElement> {
        if depth > MAX_XML_DEPTH {
            bail!("XML nesting exceeds maximum depth ({MAX_XML_DEPTH})");
        }
        if !self.rest().starts_with('<') {
            bail!("expected `<` at byte {}", self.pos);
        }
        self.pos += 1;
        let tag = self.parse_name()?;
        let mut attrs = Vec::new();
        loop {
            self.skip_ws();
            let r = self.rest();
            if r.starts_with("/>") {
                self.pos += 2;
                return Ok(XmlElement {
                    tag,
                    attrs,
                    children: Vec::new(),
                });
            }
            if r.starts_with('>') {
                self.pos += 1;
                break;
            }
            if r.is_empty() {
                bail!("unexpected EOF inside `<{tag}>` opening tag");
            }
            let attr_name = self.parse_name()?;
            self.skip_ws();
            if !self.rest().starts_with('=') {
                bail!("expected `=` after attribute `{attr_name}` in `<{tag}>`");
            }
            self.pos += 1;
            self.skip_ws();
            let val = self.parse_attr_value()?;
            attrs.push((attr_name, val));
        }

        let mut children = Vec::new();
        loop {
            let r = self.rest();
            if r.is_empty() {
                bail!("unclosed XML element `<{tag}>`");
            }
            if r.starts_with("</") {
                self.pos += 2;
                let close = self.parse_name()?;
                self.skip_ws();
                if !self.rest().starts_with('>') {
                    bail!("expected `>` closing `</{close}>`");
                }
                self.pos += 1;
                if close != tag {
                    bail!("mismatched XML closing tag `</{close}>` for `<{tag}>`");
                }
                break;
            }
            if r.starts_with("<!--") {
                let end = r
                    .find("-->")
                    .ok_or_else(|| anyhow::anyhow!("unterminated XML comment"))?;
                self.pos += end + 3;
            } else if r.starts_with("<![CDATA[") {
                let end = r
                    .find("]]>")
                    .ok_or_else(|| anyhow::anyhow!("unterminated CDATA section"))?;
                let text = r[9..end].to_string();
                self.pos += end + 3;
                if !text.is_empty() {
                    children.push(XmlChild::Text(text));
                }
            } else if r.starts_with("<?") {
                let end = r
                    .find("?>")
                    .ok_or_else(|| anyhow::anyhow!("unterminated XML PI"))?;
                self.pos += end + 2;
            } else if r.starts_with('<') {
                children.push(XmlChild::Element(self.parse_element(depth + 1)?));
            } else {
                let next_lt = r.find('<').unwrap_or(r.len());
                let raw = &r[..next_lt];
                self.pos += next_lt;
                let decoded = unescape_xml(raw);
                if !decoded.is_empty() {
                    children.push(XmlChild::Text(decoded));
                }
            }
        }
        Ok(XmlElement {
            tag,
            attrs,
            children,
        })
    }

    fn parse_name(&mut self) -> Result<String> {
        let start = self.pos;
        while let Some(c) = self.rest().chars().next() {
            if c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.') {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        if self.pos == start {
            bail!("expected XML name at byte {}", self.pos);
        }
        Ok(self.s[start..self.pos].to_string())
    }

    fn parse_attr_value(&mut self) -> Result<String> {
        let quote = self
            .rest()
            .chars()
            .next()
            .filter(|&c| c == '"' || c == '\'')
            .ok_or_else(|| anyhow::anyhow!("expected quote for XML attribute at {}", self.pos))?;
        self.pos += 1;
        let rest = self.rest();
        let end = rest
            .find(quote)
            .ok_or_else(|| anyhow::anyhow!("unterminated XML attribute value"))?;
        let raw = &rest[..end];
        self.pos += end + 1;
        Ok(unescape_xml(raw))
    }
}

/// Unescape XML character references (`&amp;`, `&lt;`, `&#123;`, `&#x1F;`, ...).
pub(crate) fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                num if num.starts_with("#x") || num.starts_with("#X") => {
                    u32::from_str_radix(&num[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                num if num.starts_with('#') => {
                    num[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Escape text for XML content and attribute values.
pub(crate) fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}
