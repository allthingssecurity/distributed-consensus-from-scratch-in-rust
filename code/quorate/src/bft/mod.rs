//! Chapter 10: Gary fiddles the ledger. Four shops (ruth, alan, jess and
//! gary), and one of them may lie: tell different shops different things,
//! vote twice, keep quiet. Agreement that survives f such shops needs
//! 3f + 1 of them.
//!
//!   auth        per-pair keys and HMAC-SHA-256 tags (the copied vendor code)
//!   pbft        PBFT's normal case: pre-prepare, prepare, commit
//!   liar        Gary's shop: the same PBFT inside, lies on the way out
//!   scenarios   `quorate sim --scenario ledger|gary-lies|chain|dag`
//!   hunt        chapter 8's hunt with a liar, `--protocol pbft`
//!   hotstuff    chained HotStuff's commit rule: three certified blocks
//!   dag         a round-based DAG of blocks, Bullshark's commit rule

pub mod auth;
pub mod dag;
pub mod hotstuff;
pub mod hunt;
pub mod liar;
pub mod pbft;
pub mod scenarios;
