pub mod analysis;
pub mod base;
pub mod engine;
pub mod frameworks;
pub mod interface;
pub mod output;
pub mod parsers;

pub use analysis::{checkers, compatibility, graph, hotspots};
pub(crate) use analysis::diff_scope;
pub use base::{cache, config, constants, discovery, languages, models};
pub(crate) use base::profile;
pub use interface::cli;
pub(crate) use interface::mcp;
pub use output::{formatters, sarif};
