//! `hamnava-agent`: the closed tool set, deterministic policy engine,
//! hash-chained ledger, and agent loop.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

pub(crate) mod chord;
pub mod error;
pub mod injector_tag;
pub mod interrupt;
pub mod known_urls;
pub mod ledger;
pub mod loop_;
pub mod policy;
pub mod role;
pub mod schema;
pub mod teamwork;
pub mod tool;

pub use error::AgentError;
pub use injector_tag::TaggedInjector;
pub use interrupt::{InterruptMonitor, MonitorSignal, NoOpMonitor, PointerDisplacementMonitor};
pub use known_urls::KnownUrls;
pub use loop_::{
    AgentLoop, AgentLoopLimits, AgentProvider, ConfirmPrompt, PlanStream, PlannedCall,
    PolicyContextSource, StepOutcome, StepReport, ToolSchema,
};
pub use policy::evaluate::{looks_like_secret, visible_name};
pub use policy::{
    evaluate, AgentState, DefaultPolicyEngine, LedgerEntry, PolicyClass, PolicyContext,
    PolicyDecision, PolicyEngine, RiskLevel, TrustLevel, PREAPPROVABLE_TOOLS,
};
pub use tool::{
    CanvasMode, CanvasSize, ClickButton, ClickCount, ControlAction, ControlState, DocumentFormat,
    DrawPoint, Shape, ShapeKind, ToolCall,
};
