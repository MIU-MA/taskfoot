//! Shared offline report template. Fill trusted tokens before inserting data
//! so an untrusted filename cannot add script or replace a template marker.
use serde::Serialize;

pub fn html(template: &str, data: &impl Serialize) -> String {
    let inert = serde_json::to_string(data)
        .expect("report data")
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    template
        .replace("__TASKFOOT_NONCE__", &nonce)
        .replace("__TASKFOOT_VERSION__", taskfoot::contracts::VERSION)
        .replacen("__TASKFOOT_JSON__", &inert, 1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn escaped_data_cannot_change_the_page_template() {
        let output = super::html(
            "__TASKFOOT_NONCE__\n__TASKFOOT_JSON__",
            &"</script><script>test & __TASKFOOT_NONCE__ \u{2028}",
        );
        assert!(!output.contains('<') && !output.contains('&'));
        assert_eq!(output.matches("__TASKFOOT_NONCE__").count(), 1);
        assert_eq!(output.lines().count(), 2);
    }
}
