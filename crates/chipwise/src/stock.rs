//! Layer 2: the in-process stock.
//!
//! A plan hands out immutable stock snapshots as [StockView], the interface
//! planners ask: [crate::Plan::stock_at_entry], [crate::Plan::stock_before]
//! and [crate::Plan::final_stock].

//!
//! A host that brings its own stock model gives the engine a
//! [StockBuilder] in [crate::EngineOptions::stock].

pub use chipwise_stockview::{
    Built, StockBlank, StockBuilder, StockSnapshot, StockView, stock_refusal,
};
