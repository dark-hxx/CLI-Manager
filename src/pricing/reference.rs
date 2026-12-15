//! Offline reference prices only. USD per million tokens, not a live provider quote.
//! Model IDs and prices checked against CLI-Manager's reference table (2026-12-15).
use super::{Pricing, Rates};

// Thousandths of a dollar; keep groups with the same four prices together.
const REFERENCE: &[([u64; 4], &[&str])] = &[
    (
        [15000, 75000, 1500, 18750],
        &[
            "claude-3-opus",
            "claude-3-opus-20240229",
            "claude-fable-5",
            "claude-opus-4",
            "claude-opus-4-1",
            "claude-opus-4-6",
            "claude-opus-4-7",
            "claude-opus-4-8",
        ],
    ),
    (
        [3000, 15000, 300, 3750],
        &[
            "claude-3-sonnet",
            "claude-3-sonnet-20240229",
            "claude-3-5-sonnet",
            "claude-3-5-sonnet-20240620",
            "claude-3-5-sonnet-20241022",
            "claude-3-7-sonnet",
            "claude-sonnet-4",
            "claude-sonnet-4-2",
            "claude-sonnet-4-5",
            "claude-sonnet-4-6",
        ],
    ),
    (
        [800, 4000, 80, 1000],
        &[
            "claude-3-5-haiku",
            "claude-3-5-haiku-20241022",
            "claude-haiku-4",
            "claude-haiku-4-2",
            "claude-haiku-4-5",
        ],
    ),
    ([250, 1250, 30, 300], &["claude-3-haiku"]),
    ([300, 1500, 30, 300], &["claude-3-haiku-20240307"]),
    ([2000, 8000, 500, 0], &["gpt-4-1", "o3"]),
    ([400, 1600, 100, 0], &["gpt-4-1-mini"]),
    ([2500, 10000, 1250, 0], &["gpt-4o"]),
    ([150, 600, 75, 0], &["gpt-4o-mini"]),
    ([1250, 10000, 125, 0], &["gpt-5"]),
    ([250, 2000, 25, 0], &["gpt-5-mini"]),
    ([50, 400, 5, 0], &["gpt-5-nano"]),
    ([550, 2200, 550, 0], &["o3-mini"]),
    ([2500, 10000, 625, 0], &["o4"]),
    ([1100, 4400, 275, 0], &["o4-mini"]),
];

impl Pricing {
    pub(crate) fn seed_if_empty(&mut self) {
        if !self.0.is_empty() {
            return;
        }
        for &(prices, models) in REFERENCE {
            for &id in models {
                self.0.insert(
                    id.to_owned(),
                    Rates {
                        usd_e8: prices.map(|n| n * (super::SCALE / 1000)),
                        builtin: true,
                        ..Default::default()
                    },
                );
            }
        }
    }
}
