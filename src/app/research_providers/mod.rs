//! Concrete HTTP adapters implementing the research data provider traits.

pub mod sec_edgar;

pub use sec_edgar::SecEdgarProvider;
