//! The template library (AWD-340): one place to find, save and use
//! templates of pages, sheets, whiteboards and artifacts.
//!
//! A template is an ordinary thing of its kind with `is_template` set. It
//! lives in a space like anything else, and the space says which library it
//! is in and who sees it:
//!
//! - the workspace's own space is the workspace's library;
//! - a project's or a team's space is that space's library;
//! - someone's own space is their personal library;
//! - the built-in ones ship with the server.
//!
//! `thing_template_save` makes a template from something: a copy that keeps
//! the structure and leaves behind what belongs to the original's readers
//! (see [`ops`]). `thing_from_template` starts a new thing from one, the
//! same way. A template is a copy and grants nothing: both calls need the
//! right to make that kind of thing where the copy goes, and reading the
//! source. Whatever was made from a template stays as it was made; changing
//! the template later changes no copy.

pub mod ops;
