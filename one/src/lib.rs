//! Fenêtres de RT One reprises telles quelles dans RT Link : propriétés, éditeur de mix, voice track et
//! enregistreur. Une correction faite dans RT One (`app/src`) est à reporter ici, dans le fichier du même nom.
//!
//! Écrits pour RT Link : `app` (ce qui entoure les fenêtres), `remote` (les sons reçus de RT One), `engine`
//! (sans effet ici) et `logger` (les mêmes journaux, dans le dossier de RT Link).

#![allow(dead_code, clippy::all)]

#[macro_use]
pub mod i18n;
#[macro_use]
extern crate rt_macros;
pub mod action_list;
pub mod actions;
pub mod ai_view;
pub mod airtime;
pub mod app;
pub mod audio;
pub mod automix;
pub mod bulk;
pub mod clash;
pub mod columns;
pub mod command;
mod bus;
mod csv_io;
mod cuert;
pub mod dupes;
pub mod dupes_ui;
pub mod dialog;
pub mod editors;
mod engine;
pub mod ffmpeg;
pub mod guard;
mod length;
pub mod logger;
mod loudness;
pub mod marks;
pub mod mic_right;
pub mod mix_editor;
pub mod mix_lib;
pub mod pick;
pub mod model;
pub mod random_rule;
pub mod recorder;
pub mod refrain;
pub mod remote;
pub mod streaming;
pub mod tags;
pub mod story;
pub mod stretch;
pub mod theme;
mod views;
pub mod voice_track;
pub mod widgets;
pub mod width;
pub mod windows;
