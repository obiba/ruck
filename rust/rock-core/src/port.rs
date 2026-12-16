//! Port of Rock's behavior. Wave 1: node info.

/// `node.*` in application.yml (NodeProperties.java). Empty values keep the defaults.
#[derive(Debug, Clone)]
pub struct Node {
    pub id: String,
    pub kind: String,
    pub cluster: String,
    pub tags: Vec<String>,
    pub server: Option<String>,
}

impl Default for Node {
    fn default() -> Self {
        Node {
            id: "rserver".into(),
            kind: "rock".into(),
            cluster: "default".into(),
            tags: vec![],
            server: None,
        }
    }
}

impl Node {
    /// NodeProperties.asJSON: hand-formatted, no escaping, exactly as Rock writes it.
    pub fn as_json(&self) -> String {
        self.json("id")
    }

    /// OpalRegistry.asOpalAppJSON: the same, with the id as `name`.
    pub fn as_opal_app_json(&self) -> String {
        self.json("name")
    }

    fn json(&self, id_key: &str) -> String {
        let mut body = format!(
            "\"{id_key}\": \"{}\", \"type\": \"{}\", \"cluster\": \"{}\"",
            self.id, self.kind, self.cluster
        );
        if self.tags.is_empty() {
            body.push_str(",\"tags\": []");
        } else {
            body.push_str(&format!(",\"tags\": [\"{}\"]", self.tags.join("\", \"")));
        }
        if let Some(server) = self.server.as_deref().filter(|s| !s.is_empty()) {
            body.push_str(&format!(",\"server\": \"{server}\""));
        }
        format!("{{ {body} }}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_json_default() {
        assert_eq!(
            Node::default().as_json(),
            r#"{ "id": "rserver", "type": "rock", "cluster": "default","tags": [] }"#
        );
    }

    #[test]
    fn opal_app_json() {
        assert_eq!(
            Node::default().as_opal_app_json(),
            r#"{ "name": "rserver", "type": "rock", "cluster": "default","tags": [] }"#
        );
    }

    #[test]
    fn node_json_tags_server() {
        let n = Node {
            tags: vec!["a".into(), "b".into()],
            server: Some("http://x:8085".into()),
            ..Node::default()
        };
        assert_eq!(
            n.as_json(),
            r#"{ "id": "rserver", "type": "rock", "cluster": "default","tags": ["a", "b"],"server": "http://x:8085" }"#
        );
    }
}
