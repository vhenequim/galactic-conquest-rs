//! Lua tables with an array part and an insertion-ordered hash part.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use super::value::{TableRef, Value};
use super::{VmError, rt};

/// A hash key: any value but `nil` and NaN. Numbers hash by their bits
/// (with `-0` folded into `0`), strings by content, reference types by
/// identity.
#[derive(Clone)]
pub(crate) struct Key(Value);

impl Key {
    fn new(v: Value) -> Result<Key, VmError> {
        match v {
            Value::Nil => Err(rt("table index is nil")),
            Value::Number(n) if n.is_nan() => Err(rt("table index is NaN")),
            Value::Number(0.0) => Ok(Key(Value::Number(0.0))),
            v => Ok(Key(v)),
        }
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.0.raw_eq(&other.0)
    }
}

impl Eq for Key {}

impl Hash for Key {
    fn hash<H: Hasher>(&self, h: &mut H) {
        match &self.0 {
            Value::Nil => 0u8.hash(h),
            Value::Bool(b) => (1u8, *b).hash(h),
            Value::Number(n) => (2u8, n.to_bits()).hash(h),
            Value::Str(s) => (3u8, s.as_bytes()).hash(h),
            Value::Table(t) => (4u8, Rc::as_ptr(&t.0) as usize).hash(h),
            Value::Function(f) => {
                5u8.hash(h);
                match f {
                    super::LuaFunction::Lua(c) => (Rc::as_ptr(c) as *const () as usize).hash(h),
                    super::LuaFunction::Native(n) => (Rc::as_ptr(n) as *const () as usize).hash(h),
                }
            }
            Value::Stub(s) => (6u8, Rc::as_ptr(&s.0) as *const u8 as usize).hash(h),
        }
    }
}

/// The 1-based array index a number key maps to, if it is a positive integer.
fn array_index(v: &Value) -> Option<usize> {
    match v {
        Value::Number(n) if *n >= 1.0 && n.fract() == 0.0 && *n < 16_777_216.0 => Some(*n as usize),
        _ => None,
    }
}

/// A Lua table.
///
/// Keys `1..=n` live in a dense array part as long as they are contiguous;
/// everything else lives in a hash part that remembers insertion order.
///
/// **Iteration order** (`next`, `pairs`): the array part in ascending index
/// order (skipping `nil` holes), then the hash part in the order keys were
/// first inserted. Assigning to an existing key keeps its position; clearing
/// a key and setting it again also keeps the old position unless the hash
/// part was compacted in between (compaction happens only when a new key is
/// inserted, which Lua forbids during a traversal anyway). Stock Lua iterates
/// the hash part in hash order instead; the scripts read here do not depend
/// on that order, and construction order is easier to reason about.
#[derive(Default)]
pub struct Table {
    arr: Vec<Value>,
    slots: Vec<(Key, Value)>,
    index: HashMap<Key, usize>,
    /// Slots whose value is `nil` (cleared keys kept for `next`).
    dead: usize,
    pub(crate) meta: Option<TableRef>,
    /// Size recorded by `table.setn` / `insert` / `remove` (Lua 5.0 keeps
    /// it in a side table; here it lives on the table).
    size: Option<usize>,
}

impl Table {
    pub fn new() -> Self {
        Self::default()
    }

    /// A table holding `values` at `1..=n`.
    pub fn from_values(values: Vec<Value>) -> Self {
        let mut t = Table::new();
        for (i, v) in values.into_iter().enumerate() {
            // Integer keys are always valid.
            let _ = t.set(Value::Number((i + 1) as f32), v);
        }
        t
    }

    /// Raw read.
    pub fn get(&self, key: &Value) -> Value {
        if let Some(i) = array_index(key)
            && i <= self.arr.len()
        {
            return self.arr[i - 1].clone();
        }
        let k = match key {
            Value::Nil => return Value::Nil,
            Value::Number(n) if n.is_nan() => return Value::Nil,
            Value::Number(n) if *n == 0.0 => Key(Value::Number(0.0)),
            v => Key(v.clone()),
        };
        match self.index.get(&k) {
            Some(&j) => self.slots[j].1.clone(),
            None => Value::Nil,
        }
    }

    /// Raw read of a string key.
    pub fn get_str(&self, key: &str) -> Value {
        self.get(&Value::str(key))
    }

    /// Raw write; `nil` removes the entry. Fails for a `nil` or NaN key.
    pub fn set(&mut self, key: Value, value: Value) -> Result<(), VmError> {
        let k = Key::new(key)?;
        if let Some(i) = array_index(&k.0) {
            let n = self.arr.len();
            if i <= n {
                self.arr[i - 1] = value;
                if i == n {
                    while self.arr.last().is_some_and(Value::is_nil) {
                        self.arr.pop();
                    }
                }
                return Ok(());
            }
            let live_in_hash = self.index.get(&k).is_some_and(|&j| !self.slots[j].1.is_nil());
            if i == n + 1 && !value.is_nil() && !live_in_hash {
                self.arr.push(value);
                self.migrate();
                return Ok(());
            }
        }
        match self.index.get(&k) {
            Some(&j) => {
                let slot = &mut self.slots[j].1;
                match (slot.is_nil(), value.is_nil()) {
                    (false, true) => self.dead += 1,
                    (true, false) => self.dead -= 1,
                    _ => {}
                }
                *slot = value;
            }
            None if value.is_nil() => {}
            None => {
                if self.dead > 16 && self.dead * 2 > self.slots.len() {
                    self.compact();
                }
                self.index.insert(k.clone(), self.slots.len());
                self.slots.push((k, value));
            }
        }
        Ok(())
    }

    /// Move keys `n+1, n+2, ...` from the hash part into the array part.
    fn migrate(&mut self) {
        loop {
            let k = Key(Value::Number((self.arr.len() + 1) as f32));
            let Some(&j) = self.index.get(&k) else { break };
            let v = std::mem::take(&mut self.slots[j].1);
            if v.is_nil() {
                break;
            }
            // The key now lives in the array part: forget its hash slot, so
            // `next` resumes in the array part (not after this slot).
            self.index.remove(&k);
            self.dead += 1;
            self.arr.push(v);
        }
    }

    /// Drop cleared slots and rebuild the index.
    fn compact(&mut self) {
        self.slots.retain(|(_, v)| !v.is_nil());
        self.index = self.slots.iter().enumerate().map(|(j, (k, _))| (k.clone(), j)).collect();
        self.dead = 0;
    }

    /// The entry after `key` in iteration order (`nil` starts), or `None`
    /// at the end. Fails for a key that is not in the table.
    pub fn next(&self, key: &Value) -> Result<Option<(Value, Value)>, VmError> {
        let mut start_slot = 0;
        let mut arr_from = 0;
        if !key.is_nil() {
            let k = Key::new(key.clone())?;
            match (array_index(key), self.index.get(&k)) {
                (Some(i), _) if i <= self.arr.len() => arr_from = i,
                (_, Some(&j)) => {
                    arr_from = self.arr.len();
                    start_slot = j + 1;
                }
                // An array key past a shrunk array part.
                (Some(i), None) => arr_from = i,
                (None, None) => return Err(super::rt("invalid key to `next'")),
            }
        }
        for (n, v) in self.arr.iter().enumerate().skip(arr_from) {
            if !v.is_nil() {
                return Ok(Some((Value::Number((n + 1) as f32), v.clone())));
            }
        }
        Ok(self.slots[start_slot.min(self.slots.len())..]
            .iter()
            .find(|(_, v)| !v.is_nil())
            .map(|(k, v)| (k.0.clone(), v.clone())))
    }

    /// Every non-nil entry, in iteration order.
    pub fn pairs(&self) -> Vec<(Value, Value)> {
        let arr = self
            .arr
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.is_nil())
            .map(|(i, v)| (Value::Number((i + 1) as f32), v.clone()));
        let hash = self.slots.iter().filter(|(_, v)| !v.is_nil()).map(|(k, v)| (k.0.clone(), v.clone()));
        arr.chain(hash).collect()
    }

    /// `table.getn` as Lua 5.0 computes it: the numeric field `n` if
    /// present, else the size set by `table.setn`/`insert`/`remove`, else
    /// the count of non-nil values from `t[1]` up to the first `nil`.
    pub fn getn(&self) -> usize {
        if let Value::Number(n) = self.get_str("n")
            && n >= 0.0
        {
            return n as usize;
        }
        if let Some(s) = self.size {
            return s;
        }
        let mut n = self.arr.iter().take_while(|v| !v.is_nil()).count();
        if n == self.arr.len() {
            while !self.get(&Value::Number((n + 1) as f32)).is_nil() {
                n += 1;
            }
        }
        n
    }

    /// `luaL_setn`: sets the `n` field if the table has a numeric one,
    /// else records the size.
    pub fn setn(&mut self, n: usize) {
        if matches!(self.get_str("n"), Value::Number(_)) {
            let _ = self.set(Value::str("n"), Value::Number(n as f32));
        } else {
            self.size = Some(n);
        }
    }

    pub fn metatable(&self) -> Option<&TableRef> {
        self.meta.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(x: f32) -> Value {
        Value::Number(x)
    }

    #[test]
    fn array_and_hash_parts() {
        let mut t = Table::new();
        t.set(n(0.0), n(10.0)).unwrap();
        t.set(n(1.0), n(11.0)).unwrap();
        t.set(n(3.0), n(13.0)).unwrap();
        t.set(Value::str("x"), n(1.0)).unwrap();
        t.set(n(2.0), n(12.0)).unwrap();
        // 3 migrated into the array part once 2 arrived.
        assert_eq!(t.arr.len(), 3);
        assert_eq!(t.getn(), 3);
        let keys: Vec<String> = t.pairs().iter().map(|(k, _)| k.to_display()).collect();
        assert_eq!(keys, ["1", "2", "3", "0", "x"]);
        assert!(t.set(Value::Nil, n(1.0)).is_err());
        assert!(t.set(n(f32::NAN), n(1.0)).is_err());
        assert!(t.get(&n(-0.0)).raw_eq(&n(10.0)));
    }

    #[test]
    fn next_survives_clearing_during_traversal() {
        let mut t = Table::new();
        for (i, k) in ["a", "b", "c", "d"].iter().enumerate() {
            t.set(Value::str(*k), n(i as f32)).unwrap();
        }
        let mut seen = vec![];
        let mut k = Value::Nil;
        while let Some((nk, _)) = t.next(&k).unwrap() {
            seen.push(nk.to_display());
            t.set(nk.clone(), Value::Nil).unwrap();
            k = nk;
        }
        assert_eq!(seen, ["a", "b", "c", "d"]);
        assert!(t.pairs().is_empty());
        assert!(t.next(&Value::str("zz")).is_err());
    }

    #[test]
    fn next_survives_clearing_migrated_array_keys() {
        // `t.x = 1; t[2] = "b"; t[1] = "a"`: 2 goes to the hash part after x, then
        // migrates into the array part when 1 arrives. Clearing 1 and 2 during the
        // walk shrinks the array part; x must still be visited.
        let mut t = Table::new();
        t.set(Value::str("x"), n(1.0)).unwrap();
        t.set(n(2.0), Value::str("b")).unwrap();
        t.set(n(1.0), Value::str("a")).unwrap();
        let mut seen = vec![];
        let mut k = Value::Nil;
        while let Some((nk, _)) = t.next(&k).unwrap() {
            seen.push(nk.to_display());
            t.set(nk.clone(), Value::Nil).unwrap();
            k = nk;
        }
        assert_eq!(seen, ["1", "2", "x"]);
        assert!(t.pairs().is_empty());
    }

    #[test]
    fn getn_rules() {
        let mut t = Table::from_values(vec![n(1.0), n(2.0), n(3.0)]);
        assert_eq!(t.getn(), 3);
        t.set(n(3.0), Value::Nil).unwrap();
        assert_eq!(t.getn(), 2);
        t.setn(7);
        assert_eq!(t.getn(), 7);
        t.set(Value::str("n"), n(1.0)).unwrap();
        assert_eq!(t.getn(), 1);
    }

    #[test]
    fn compaction_keeps_live_keys() {
        let mut t = Table::new();
        for i in 0..100 {
            t.set(Value::str(format!("k{i}")), n(i as f32)).unwrap();
        }
        for i in 0..90 {
            t.set(Value::str(format!("k{i}")), Value::Nil).unwrap();
        }
        t.set(Value::str("new"), n(1.0)).unwrap();
        assert!(t.slots.len() < 100);
        assert_eq!(t.pairs().len(), 11);
        assert!(t.get_str("k95").raw_eq(&n(95.0)));
    }
}
