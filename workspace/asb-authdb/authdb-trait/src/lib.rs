use kvdb::{DBOp, DBTransaction, KeyValueDB};
use std::sync::Arc;

pub trait AuthDB {
    fn get(&self, key: Vec<u8>) -> Option<Box<[u8]>>;
    fn set(&mut self, key: Vec<u8>, value: Vec<u8>);
    fn commit(&mut self, index: usize);

    fn flush_all(&mut self) {}
    fn backend(&self) -> Option<&dyn KeyValueDB>;

    /// Print optimization analysis statistics (optional)
    ///
    /// Default implementation is empty, implementations that support statistics can override this method.
    fn print_optimization_stats(&self) {}

    /// Get tree height (optional)
    ///
    /// Tree height definition: max leaf depth + 1 (empty tree returns 0, single node returns 1)
    /// Default implementation returns None, supported implementations can override this method.
    fn get_tree_height(&self) -> Option<u32> {
        None
    }
}

impl AuthDB for Arc<dyn KeyValueDB> {
    fn get(&self, key: Vec<u8>) -> Option<Box<[u8]>> {
        KeyValueDB::get(&**self, 0, key.as_ref())
            .unwrap()
            .map(|x| x.into_boxed_slice())
    }

    fn set(&mut self, key: Vec<u8>, value: Vec<u8>) {
        self.write_buffered(DBTransaction {
            ops: vec![DBOp::Insert {
                col: 0,
                key: key.into(),
                value,
            }],
        });
    }

    fn commit(&mut self, _index: usize) {
        self.flush().unwrap()
    }

    fn backend(&self) -> Option<&dyn KeyValueDB> {
        Some(&**self)
    }
}

impl<T: AuthDB + ?Sized> AuthDB for Box<T> {
    fn get(&self, key: Vec<u8>) -> Option<Box<[u8]>> { (**self).get(key) }
    fn set(&mut self, key: Vec<u8>, value: Vec<u8>) { (**self).set(key, value) }
    fn commit(&mut self, index: usize) { (**self).commit(index) }
    fn flush_all(&mut self) { (**self).flush_all() }
    fn backend(&self) -> Option<&dyn KeyValueDB> { (**self).backend() }
    fn print_optimization_stats(&self) { (**self).print_optimization_stats() }
    fn get_tree_height(&self) -> Option<u32> { (**self).get_tree_height() }
}
