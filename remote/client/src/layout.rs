// tako-core — shared terminal layouts
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use crate::{Client, wire::Result};
use serde_json::{Value, json};

impl Client {
    pub fn layout(&mut self) -> Result<Value> {
        self.call("layout.get", json!({}))
    }

    pub fn set_layout(&mut self, base: u64, layout: Value) -> Result<Value> {
        self.call("layout.set", json!({"base":base,"layout":layout}))
    }
}
