//! A small XML tree for reading songs of other programs.

/// Deepest nesting that is read: walking the tree must not overflow the stack.
const MAX_DEPTH: usize = 200;

/// Most elements and attributes read. Packed, hundreds of megabytes of them take little
/// space in a file, but many gigabytes in memory.
const MAX_PARTS: usize = 6_000_000;

/// An XML element.
#[derive(Debug, Default)]
pub(crate) struct Node {
    /// Tag name.
    pub name: String,
    /// Attributes in file order.
    pub attrs: Vec<(String, String)>,
    /// Elements directly inside.
    pub children: Vec<Node>,
    /// Its CDATA text.
    pub text: String,
}

impl Node {
    /// The attribute `key`.
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// The attribute `key` as a number.
    pub fn num(&self, key: &str) -> Option<f64> {
        self.attr(key)?.trim().parse().ok()
    }

    /// The first element named `name` directly inside.
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    /// All elements named `name` directly inside.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// The first element named `name` at any depth below.
    pub fn find(&self, name: &str) -> Option<&Node> {
        self.children.iter().find_map(|c| {
            if c.name == name {
                Some(c)
            } else {
                c.find(name)
            }
        })
    }
}

/// Reads `xml`; its outermost element must be named `root_name`.
pub(crate) fn parse(xml: &str, root_name: &str) -> Result<Node, String> {
    use quick_xml::events::{BytesStart, Event};
    let mut reader = quick_xml::Reader::from_str(xml);
    let element = |e: &BytesStart| -> Result<Node, String> {
        let mut node = Node {
            name: String::from_utf8_lossy(e.name().as_ref()).into_owned(),
            ..Node::default()
        };
        for a in e.attributes() {
            let a = a.map_err(|e| e.to_string())?;
            let key = String::from_utf8_lossy(a.key.as_ref()).into_owned();
            let value = a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|e| e.to_string())?
                .into_owned();
            node.attrs.push((key, value));
        }
        Ok(node)
    };
    let mut stack: Vec<Node> = vec![Node::default()];
    let mut parts = 0;
    let mut counted = |node: Node| -> Result<Node, String> {
        parts += 1 + node.attrs.len();
        if parts > MAX_PARTS {
            return Err("the file holds too much".to_owned());
        }
        Ok(node)
    };
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) => {
                if stack.len() > MAX_DEPTH {
                    return Err("the file is damaged (nested too deeply)".to_owned());
                }
                stack.push(counted(element(&e)?)?);
            }
            Event::Empty(e) => {
                let node = counted(element(&e)?)?;
                if let Some(top) = stack.last_mut() {
                    top.children.push(node);
                }
            }
            Event::End(_) => {
                let node = stack.pop().ok_or("unbalanced XML")?;
                stack
                    .last_mut()
                    .ok_or("unbalanced XML")?
                    .children
                    .push(node);
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&String::from_utf8_lossy(&t));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let mut root = stack.pop().ok_or("empty XML")?;
    root.children
        .pop()
        .filter(|n| n.name == root_name)
        .ok_or_else(|| format!("wrong kind of file (no <{root_name}>)"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// How many changed files a test tries (`MUSITON_ROUNDS`).
    pub(crate) fn rounds() -> u64 {
        let rounds = std::env::var("MUSITON_ROUNDS").ok();
        rounds.and_then(|r| r.parse().ok()).unwrap_or(60)
    }

    /// `text` with senseless values in some of its attributes that hold numbers.
    pub(crate) fn with_odd_numbers(text: &str, seed: u64) -> String {
        const ODD: [&str; 12] = [
            "0",
            "-1",
            "1e30",
            "-1e30",
            "NaN",
            "inf",
            "255",
            "99999999999",
            "",
            "x",
            "1e-30",
            "9223372036854775807",
        ];
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        // Every second part is the value of an attribute.
        let mut parts: Vec<&str> = text.split('"').collect();
        let numbers: Vec<usize> = (1..parts.len())
            .step_by(2)
            .filter(|i| parts[*i].parse::<f64>().is_ok())
            .collect();
        for _ in 0..=below(6) {
            parts[numbers[below(numbers.len())]] = ODD[below(ODD.len())];
        }
        parts.join("\"")
    }

    #[test]
    fn a_file_with_endless_elements_is_refused() {
        let text = format!("<Project>{}</Project>", "<a/>".repeat(MAX_PARTS + 1));
        assert!(parse(&text, "Project").unwrap_err().contains("too much"));
        let few = format!("<Project>{}</Project>", "<a b=\"1\"/>".repeat(1000));
        assert_eq!(parse(&few, "Project").unwrap().children.len(), 1000);
    }

    #[test]
    fn deep_nesting_is_an_error_and_not_a_crash() {
        let nested = |n: usize| format!("<a>{}{}</a>", "<b>".repeat(n), "</b>".repeat(n));
        assert!(parse(&nested(100), "a").is_ok());
        assert!(parse(&nested(100_000), "a").is_err());
    }
}
