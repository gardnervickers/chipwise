//! Layer 2: the in-process stock.
//!
//! A plan hands out immutable stock snapshots as [StockView], the interface
//! planners ask: [crate::Plan::stock_at_entry], [crate::Plan::stock_before]
//! and [crate::Plan::final_stock].

pub use chipwise_stockview::StockView;
