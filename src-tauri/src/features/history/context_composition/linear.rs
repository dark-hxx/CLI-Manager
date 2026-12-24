//! 按追加顺序构成提示词的会话历史，供没有分支结构的来源共用。

use super::*;

struct LatestRequest {
    usage: RequestUsage,
    // 请求内容为 items[..end]；历史被压缩或回退前先固化为 frozen。
    end: usize,
    frozen: Option<Totals>,
}

#[derive(Default)]
pub(super) struct LinearHistory {
    pub(super) session_id: Option<String>,
    // 系统提示词与工具定义：每次请求都携带，不随压缩丢弃。
    pub(super) definitions: Vec<Contribution>,
    pub(super) tools_recorded: bool,
    items: Vec<Contribution>,
    latest: Option<LatestRequest>,
    early_requests: Vec<Calibration>,
}

impl LinearHistory {
    // 追加一条内容并返回其位置。
    pub(super) fn push(&mut self, contribution: Contribution) -> usize {
        self.items.push(contribution);
        self.items.len() - 1
    }

    pub(super) fn len(&self) -> usize {
        self.items.len()
    }

    // 返回已追加的内容，供晚到的记录补充归类或用量。
    pub(super) fn item_mut(&mut self, position: usize) -> Option<&mut Contribution> {
        self.items.get_mut(position)
    }

    // 最近一次请求的真实总量。
    pub(super) fn latest_total(&self) -> Option<u64> {
        self.latest.as_ref().map(|request| request.usage.total)
    }

    // 登记一次请求；前几个请求立即汇总，作为固定部分的校准候选。
    pub(super) fn record_request(&mut self, usage: RequestUsage, end: usize, calibrate: bool) {
        if calibrate && self.early_requests.len() < CALIBRATION_WINDOW {
            self.early_requests.push((usage.total, self.totals(end)));
        }
        self.latest = Some(LatestRequest { usage, end, frozen: None });
    }

    // 压缩后以新的内容替换历史，最近一次请求仍按压缩前的内容展示。
    pub(super) fn replace(&mut self, items: Vec<Contribution>) {
        self.freeze_latest();
        self.items = items;
    }

    // 回退后丢弃指定位置之后的内容。
    pub(super) fn truncate(&mut self, len: usize) {
        self.freeze_latest();
        self.items.truncate(len);
    }

    // 取出指定位置之后的内容，用于压缩后保留的部分。
    pub(super) fn tail_from(&self, start: usize) -> Vec<Contribution> {
        self.items.get(start..).unwrap_or_default().to_vec()
    }

    // 计算最近一次请求的构成。
    pub(super) fn compose(&self) -> HistoryContextComposition {
        let Some(request) = &self.latest else {
            return HistoryContextComposition::empty("noRequest", self.session_id.clone());
        };
        let totals = request.frozen.clone().unwrap_or_else(|| self.totals(request.end));
        let calibration = pick_calibration(self.early_requests.iter().cloned());
        compose_request(self.session_id.clone(), &request.usage, totals, calibration.as_ref(), self.tools_recorded)
    }

    // 用外部给出的总量计算全部内容的构成；没有早期请求可校准，差额整体计为推算。
    pub(super) fn compose_with(&self, usage: &RequestUsage) -> HistoryContextComposition {
        let totals = self.totals(self.items.len());
        let calibration = (usage.total, totals.clone());
        compose_request(self.session_id.clone(), usage, totals, Some(&calibration), self.tools_recorded)
    }

    // 汇总固定定义与截至指定位置的内容。
    fn totals(&self, end: usize) -> Totals {
        let mut totals = Totals::new();
        add_all(&mut totals, &self.definitions);
        add_all(&mut totals, &self.items[..end.min(self.items.len())]);
        totals
    }

    fn freeze_latest(&mut self) {
        if let Some(end) = self.latest.as_ref().filter(|request| request.frozen.is_none()).map(|request| request.end) {
            let totals = self.totals(end);
            if let Some(request) = &mut self.latest {
                request.frozen = Some(totals);
            }
        }
    }
}
