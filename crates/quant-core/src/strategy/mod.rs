//! A strategy is data, not code: a versioned JSON document that the engine
//! validates, explains and backtests. AI writes this document and never code.

mod describe;
mod eval;
mod spec;
mod validate;

pub use describe::{describe, explain};
pub use eval::Evaluator;
pub use spec::*;
pub use validate::{ValidationError, is_symbol, parse, validate};
