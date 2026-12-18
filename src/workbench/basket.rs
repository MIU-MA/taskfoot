//! A memory-only list of selected identities. No raw path from the web page
//! can authorize a change, even when the user navigates to another directory.
use super::{
    ResultData,
    platform::{Browse, Progress},
    service::CHANGED,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use taskfoot::contracts::DirectoryId;

#[derive(Default)]
pub struct Basket(BTreeMap<String, Item>);
struct Item {
    source: Arc<Browse>,
    path: PathBuf,
    id: DirectoryId,
    bytes: u64,
}

impl Basket {
    #[cfg(windows)]
    pub fn original_key(&self, id: DirectoryId, path: &std::path::Path) -> Option<&str> {
        self.0
            .iter()
            .find(|(_, v)| v.id == id && v.path == path)
            .map(|(key, _)| key.as_str())
    }
    pub fn snapshot(&self) -> Value {
        Value::Array(
            self.0
                .iter()
                .map(|(key, item)| json!({"key":key,"path":item.path,"bytes":item.bytes}))
                .collect(),
        )
    }
    pub fn select(&mut self, source: &Arc<Browse>, key: &str) -> ResultData {
        if self.0.len() >= 64 {
            return Err("一次最多选 64 个项目，请先核对清单".into());
        }
        let (path, id, bytes) = source.cart_item(key)?;
        if self.0.values().any(|item| {
            item.id == id || item.path.starts_with(&path) || path.starts_with(&item.path)
        }) {
            return Err("此项或它的上级、下级已在清单中".into());
        }
        let roots: std::collections::HashSet<_> =
            self.0.values().map(|i| Arc::as_ptr(&i.source)).collect();
        if roots.len() >= 12 && !roots.contains(&Arc::as_ptr(source)) {
            return Err("已保留 12 次扫描，请先完成这批复核".into());
        }
        self.0.insert(
            key.to_owned(),
            Item {
                source: source.clone(),
                path,
                id,
                bytes,
            },
        );
        Ok(self.snapshot())
    }
    pub fn remove(&mut self, key: &str) -> Value {
        self.0.remove(key);
        self.snapshot()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn preview(&self, p: &Progress) -> ResultData {
        if self.0.is_empty() {
            return Err("请先勾选要复核的项目".into());
        }
        let start = Instant::now();
        let mut rows = vec![];
        let mut total = 0u64;
        let mut approved = vec![];
        for (key, item) in &self.0 {
            if p.cancelled() || start.elapsed() > Duration::from_secs(40) {
                return Err("检查已中断，请分成较小批次重试".into());
            }
            let review = item.source.recycle(key, p, false);
            if review.is_ok() {
                approved.push(key);
                total = total.checked_add(item.bytes).ok_or(CHANGED)?;
            }
            rows.push(
                json!({"key":key,"path":item.path,"bytes":item.bytes,"block":review.as_ref().err(),
                "archive":review.as_ref().is_ok_and(|v|v["archive"]==true)}),
            );
        }
        Ok(json!({"rows":rows,"bytes":total,"approved":approved}))
    }
    pub fn apply(&mut self, review: &Value, p: &Progress) -> ResultData {
        let keys = review["approved"]
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or(CHANGED)?;
        let mut results = vec![];
        let mut moved = 0;
        for v in keys {
            let key = v.as_str().ok_or(CHANGED)?;
            let Some(item) = self.0.get(key) else {
                continue;
            };
            // Reopen and check each item at the time of the shell call, even
            // after a successful full-basket revalidation. No retry/fallback.
            let result = item.source.recycle(key, p, true);
            results.push(json!({"path":item.path,"error":result.as_ref().err()}));
            if result.is_ok() {
                self.0.remove(key);
                moved += 1
            }
        }
        Ok(json!({"moved":moved,"results":results,"basket":self.snapshot()}))
    }
}
