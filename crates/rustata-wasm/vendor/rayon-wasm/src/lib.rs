//! Single-threaded sequential Rayon compatibility shim used exclusively by `crates/rustata-wasm`
//! on `wasm32-unknown-unknown` (no OS threads, no SharedArrayBuffer / COOP / COEP requirement).

use std::fmt;
use std::marker::PhantomData;
use std::ops::Range;

#[derive(Debug)]
pub struct ThreadPoolBuildError;

impl fmt::Display for ThreadPoolBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("thread pool build error")
    }
}

impl std::error::Error for ThreadPoolBuildError {}

pub struct ThreadBuilder;

impl ThreadBuilder {
    pub fn run(self) {}
    pub fn index(&self) -> usize {
        0
    }
}

pub struct ThreadPool;

impl ThreadPool {
    pub fn current_num_threads(&self) -> usize {
        1
    }

    pub fn install<OP, R>(&self, op: OP) -> R
    where
        OP: FnOnce() -> R,
    {
        op()
    }

    pub fn broadcast<OP, R>(&self, op: OP) -> Vec<R>
    where
        OP: Fn(BroadcastContext<'_>) -> R,
    {
        vec![op(BroadcastContext {
            _private: (),
            _marker: PhantomData,
        })]
    }
}

pub struct BroadcastContext<'a> {
    _private: (),
    // keep lifetime used
    #[allow(dead_code)]
    _marker: PhantomData<&'a ()>,
}

impl BroadcastContext<'_> {
    pub fn index(&self) -> usize {
        0
    }
}

#[derive(Default)]
pub struct ThreadPoolBuilder;

impl ThreadPoolBuilder {
    pub fn new() -> Self {
        Self
    }

    pub fn num_threads(self, _num_threads: usize) -> Self {
        self
    }

    pub fn thread_name<F>(self, _closure: F) -> Self
    where
        F: FnMut(usize) -> String + 'static,
    {
        self
    }

    pub fn build(self) -> Result<ThreadPool, ThreadPoolBuildError> {
        Ok(ThreadPool)
    }

    pub fn build_scoped<W, F, R>(self, _wrapper: W, with_pool: F) -> Result<R, ThreadPoolBuildError>
    where
        W: Fn(ThreadBuilder),
        F: FnOnce(&ThreadPool) -> R,
    {
        let pool = ThreadPool;
        Ok(with_pool(&pool))
    }
}

pub struct Scope<'scope> {
    _marker: PhantomData<&'scope mut &'scope ()>,
}

impl<'scope> Scope<'scope> {
    pub fn spawn<BODY>(&self, body: BODY)
    where
        BODY: FnOnce(&Scope<'scope>) + 'scope,
    {
        body(self);
    }
}

pub fn scope<'scope, OP, R>(op: OP) -> R
where
    OP: FnOnce(&Scope<'scope>) -> R,
{
    let sc = Scope {
        _marker: PhantomData,
    };
    op(&sc)
}

pub fn join<A, B, RA, RB>(oper_a: A, oper_b: B) -> (RA, RB)
where
    A: FnOnce() -> RA,
    B: FnOnce() -> RB,
{
    (oper_a(), oper_b())
}

pub fn current_thread_index() -> Option<usize> {
    Some(0)
}

pub fn current_num_threads() -> usize {
    1
}

/// Sequential wrapper implementing the subset of Rayon's parallel iterator API used by `fixreg-core`.
pub struct SeqParIter<I>(pub I);

impl<I: Iterator> SeqParIter<I> {
    pub fn map<B, F>(self, f: F) -> SeqParIter<std::iter::Map<I, F>>
    where
        F: FnMut(I::Item) -> B,
    {
        SeqParIter(self.0.map(f))
    }

    pub fn map_init<T, INIT, B, F>(self, init: INIT, mut f: F) -> SeqParIter<std::vec::IntoIter<B>>
    where
        INIT: Fn() -> T,
        F: FnMut(&mut T, I::Item) -> B,
    {
        let mut state = init();
        let out: Vec<B> = self.0.map(|item| f(&mut state, item)).collect();
        SeqParIter(out.into_iter())
    }

    pub fn filter<P>(self, predicate: P) -> SeqParIter<std::iter::Filter<I, P>>
    where
        P: FnMut(&I::Item) -> bool,
    {
        SeqParIter(self.0.filter(predicate))
    }

    pub fn filter_map<B, F>(self, f: F) -> SeqParIter<std::iter::FilterMap<I, F>>
    where
        F: FnMut(I::Item) -> Option<B>,
    {
        SeqParIter(self.0.filter_map(f))
    }

    pub fn flat_map<U, F>(self, f: F) -> SeqParIter<std::vec::IntoIter<U::Item>>
    where
        U: IntoParallelIterator,
        F: FnMut(I::Item) -> U,
    {
        let mut out = Vec::new();
        let mut f = f;
        for item in self.0 {
            out.extend(f(item).into_par_iter().0);
        }
        SeqParIter(out.into_iter())
    }

    pub fn enumerate(self) -> SeqParIter<std::iter::Enumerate<I>> {
        SeqParIter(self.0.enumerate())
    }

    pub fn zip<Z>(self, other: Z) -> SeqParIter<std::iter::Zip<I, Z::Iter>>
    where
        Z: IntoParallelIterator,
    {
        SeqParIter(self.0.zip(other.into_par_iter().0))
    }

    pub fn with_min_len(self, _min: usize) -> Self {
        self
    }

    pub fn for_each<F>(self, f: F)
    where
        F: FnMut(I::Item),
    {
        self.0.for_each(f);
    }

    pub fn for_each_init<T, INIT, F>(self, init: INIT, mut f: F)
    where
        INIT: Fn() -> T,
        F: FnMut(&mut T, I::Item),
    {
        let mut state = init();
        for item in self.0 {
            f(&mut state, item);
        }
    }

    pub fn fold<T, ID, F>(self, identity: ID, fold_op: F) -> SeqParIter<std::iter::Once<T>>
    where
        ID: Fn() -> T,
        F: Fn(T, I::Item) -> T,
    {
        let acc = self.0.fold(identity(), fold_op);
        SeqParIter(std::iter::once(acc))
    }

    pub fn reduce<ID, OP>(self, identity: ID, op: OP) -> I::Item
    where
        ID: Fn() -> I::Item,
        OP: Fn(I::Item, I::Item) -> I::Item,
    {
        self.0.reduce(op).unwrap_or_else(identity)
    }

    pub fn sum<S>(self) -> S
    where
        S: std::iter::Sum<I::Item>,
    {
        self.0.sum()
    }

    pub fn any<P>(mut self, predicate: P) -> bool
    where
        P: FnMut(I::Item) -> bool,
    {
        self.0.any(predicate)
    }

    pub fn all<P>(mut self, predicate: P) -> bool
    where
        P: FnMut(I::Item) -> bool,
    {
        self.0.all(predicate)
    }

    pub fn count(self) -> usize {
        self.0.count()
    }

    pub fn min(self) -> Option<I::Item>
    where
        I::Item: Ord,
    {
        self.0.min()
    }

    pub fn max(self) -> Option<I::Item>
    where
        I::Item: Ord,
    {
        self.0.max()
    }

    pub fn collect<C>(self) -> C
    where
        C: FromIterator<I::Item>,
    {
        self.0.collect()
    }

    pub fn unzip<A, B, FromA, FromB>(self) -> (FromA, FromB)
    where
        I: Iterator<Item = (A, B)>,
        FromA: Default + Extend<A>,
        FromB: Default + Extend<B>,
    {
        self.0.unzip()
    }
}

pub trait IntoParallelIterator: Sized {
    type Iter: Iterator<Item = Self::Item>;
    type Item;
    fn into_par_iter(self) -> SeqParIter<Self::Iter>;
}

impl<I: Iterator> IntoParallelIterator for SeqParIter<I> {
    type Iter = I;
    type Item = I::Item;
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        self
    }
}

impl IntoParallelIterator for Range<usize> {
    type Iter = Range<usize>;
    type Item = usize;
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        SeqParIter(self)
    }
}

impl IntoParallelIterator for Range<u32> {
    type Iter = Range<u32>;
    type Item = u32;
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        SeqParIter(self)
    }
}

impl IntoParallelIterator for Range<i32> {
    type Iter = Range<i32>;
    type Item = i32;
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        SeqParIter(self)
    }
}

impl<T> IntoParallelIterator for Vec<T> {
    type Iter = std::vec::IntoIter<T>;
    type Item = T;
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.into_iter())
    }
}

impl<'a, T> IntoParallelIterator for &'a [T] {
    type Iter = std::slice::Iter<'a, T>;
    type Item = &'a T;
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.iter())
    }
}

impl<'a, T> IntoParallelIterator for &'a mut [T] {
    type Iter = std::slice::IterMut<'a, T>;
    type Item = &'a mut T;
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.iter_mut())
    }
}

impl<'a, T> IntoParallelIterator for &'a Vec<T> {
    type Iter = std::slice::Iter<'a, T>;
    type Item = &'a T;
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.iter())
    }
}

impl<'a, T> IntoParallelIterator for &'a mut Vec<T> {
    type Iter = std::slice::IterMut<'a, T>;
    type Item = &'a mut T;
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.iter_mut())
    }
}

impl<A, B> IntoParallelIterator for (A, B)
where
    A: IntoParallelIterator,
    B: IntoParallelIterator,
{
    type Iter = std::iter::Zip<A::Iter, B::Iter>;
    type Item = (A::Item, B::Item);
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.0.into_par_iter().0.zip(self.1.into_par_iter().0))
    }
}

impl<A, B, C> IntoParallelIterator for (A, B, C)
where
    A: IntoParallelIterator,
    B: IntoParallelIterator,
    C: IntoParallelIterator,
{
    type Iter = std::vec::IntoIter<(A::Item, B::Item, C::Item)>;
    type Item = (A::Item, B::Item, C::Item);
    fn into_par_iter(self) -> SeqParIter<Self::Iter> {
        let mut a = self.0.into_par_iter().0;
        let mut b = self.1.into_par_iter().0;
        let mut c = self.2.into_par_iter().0;
        let mut out = Vec::new();
        while let (Some(x), Some(y), Some(z)) = (a.next(), b.next(), c.next()) {
            out.push((x, y, z));
        }
        SeqParIter(out.into_iter())
    }
}

pub trait IntoParallelRefIterator<'data> {
    type Iter: Iterator<Item = Self::Item>;
    type Item: 'data;
    fn par_iter(&'data self) -> SeqParIter<Self::Iter>;
}

impl<'data, T: 'data> IntoParallelRefIterator<'data> for [T] {
    type Iter = std::slice::Iter<'data, T>;
    type Item = &'data T;
    fn par_iter(&'data self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.iter())
    }
}

impl<'data, T: 'data> IntoParallelRefIterator<'data> for Vec<T> {
    type Iter = std::slice::Iter<'data, T>;
    type Item = &'data T;
    fn par_iter(&'data self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.iter())
    }
}

pub trait IntoParallelRefMutIterator<'data> {
    type Iter: Iterator<Item = Self::Item>;
    type Item: 'data;
    fn par_iter_mut(&'data mut self) -> SeqParIter<Self::Iter>;
}

impl<'data, T: 'data> IntoParallelRefMutIterator<'data> for [T] {
    type Iter = std::slice::IterMut<'data, T>;
    type Item = &'data mut T;
    fn par_iter_mut(&'data mut self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.iter_mut())
    }
}

impl<'data, T: 'data> IntoParallelRefMutIterator<'data> for Vec<T> {
    type Iter = std::slice::IterMut<'data, T>;
    type Item = &'data mut T;
    fn par_iter_mut(&'data mut self) -> SeqParIter<Self::Iter> {
        SeqParIter(self.iter_mut())
    }
}

pub trait ParallelSlice<T> {
    fn as_parallel_slice(&self) -> &[T];

    fn par_chunks(&self, chunk_size: usize) -> SeqParIter<std::slice::Chunks<'_, T>> {
        SeqParIter(self.as_parallel_slice().chunks(chunk_size))
    }

    fn par_windows(&self, window_size: usize) -> SeqParIter<std::slice::Windows<'_, T>> {
        SeqParIter(self.as_parallel_slice().windows(window_size))
    }
}

impl<T> ParallelSlice<T> for [T] {
    fn as_parallel_slice(&self) -> &[T] {
        self
    }
}

impl<T> ParallelSlice<T> for Vec<T> {
    fn as_parallel_slice(&self) -> &[T] {
        self.as_slice()
    }
}

pub trait ParallelSliceMut<T> {
    fn as_parallel_slice_mut(&mut self) -> &mut [T];

    fn par_chunks_mut(&mut self, chunk_size: usize) -> SeqParIter<std::slice::ChunksMut<'_, T>> {
        SeqParIter(self.as_parallel_slice_mut().chunks_mut(chunk_size))
    }

    fn par_chunks_exact_mut(
        &mut self,
        chunk_size: usize,
    ) -> SeqParIter<std::slice::ChunksExactMut<'_, T>> {
        SeqParIter(self.as_parallel_slice_mut().chunks_exact_mut(chunk_size))
    }

    fn par_sort_by_key<K, F>(&mut self, f: F)
    where
        F: FnMut(&T) -> K,
        K: Ord,
    {
        self.as_parallel_slice_mut().sort_by_key(f);
    }

    fn par_sort_unstable(&mut self)
    where
        T: Ord,
    {
        self.as_parallel_slice_mut().sort_unstable();
    }

    fn par_sort_unstable_by_key<K, F>(&mut self, f: F)
    where
        F: FnMut(&T) -> K,
        K: Ord,
    {
        self.as_parallel_slice_mut().sort_unstable_by_key(f);
    }
}

impl<T> ParallelSliceMut<T> for [T] {
    fn as_parallel_slice_mut(&mut self) -> &mut [T] {
        self
    }
}

impl<T> ParallelSliceMut<T> for Vec<T> {
    fn as_parallel_slice_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}

pub mod prelude {
    pub use super::{
        IntoParallelIterator, IntoParallelRefIterator, IntoParallelRefMutIterator, ParallelSlice,
        ParallelSliceMut,
    };
}
