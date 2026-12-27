
// ---------------------------------------------------------------------------
// Shared objects
// ---------------------------------------------------------------------------

/// An object that several variables and fields can have, as in Python: a pointer that counts how
/// many there are. Only programs without threads have these. Objects that point at each other in a
/// circle are never freed.
struct RatShared<T>(std::ptr::NonNull<RatSharedObject<T>>);

struct RatSharedObject<T> {
    count: std::cell::Cell<usize>,
    /// Is its text being made? Then it holds itself.
    is_shown: std::cell::Cell<bool>,
    value: std::cell::UnsafeCell<T>,
}

// SAFETY: programs with threads or tasks don't have shared objects. Rust asks for these because
// the same traits are used for all values.
unsafe impl<T> Send for RatShared<T> {}
unsafe impl<T> Sync for RatShared<T> {}

fn rat_share<T>(value: T) -> RatShared<T> {
    let object = RatSharedObject {
        count: std::cell::Cell::new(1),
        is_shown: std::cell::Cell::new(false),
        value: std::cell::UnsafeCell::new(value),
    };
    RatShared(std::ptr::NonNull::from(std::boxed::Box::leak(std::boxed::Box::new(object))))
}

impl<T> RatShared<T> {
    /// Does it have no object yet? Variables start like this before they get a value.
    #[inline(always)]
    fn rat_is_empty(&self) -> bool {
        self.0 == std::ptr::NonNull::dangling()
    }

    #[inline(always)]
    fn rat_object(&self) -> &RatSharedObject<T> {
        if self.rat_is_empty() {
            rat_no_object();
        }
        // SAFETY: the object is there for as long as something points to it.
        unsafe { self.0.as_ref() }
    }

    /// For changing the object. The compiler makes sure that nothing else uses a reference into
    /// the part that changes at the same time.
    #[inline(always)]
    #[allow(clippy::mut_from_ref)]
    fn rat_mut(&self) -> &mut T {
        unsafe { &mut *self.rat_object().value.get() }
    }

    /// None if the text of this object is being made already.
    fn rat_show(&self) -> Option<RatShown<'_>> {
        rat_stack_check();
        let is_shown = &self.rat_object().is_shown;
        (!is_shown.replace(true)).then_some(RatShown(is_shown))
    }
}

#[cold]
#[inline(never)]
fn rat_no_object() -> ! {
    rat_raise("AttributeError", "this object has no value yet".to_string())
}

struct RatShown<'a>(&'a std::cell::Cell<bool>);

impl Drop for RatShown<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl<T> std::ops::Deref for RatShared<T> {
    type Target = T;
    #[inline(always)]
    fn deref(&self) -> &T {
        unsafe { &*self.rat_object().value.get() }
    }
}

impl<T> Default for RatShared<T> {
    #[inline(always)]
    fn default() -> Self {
        RatShared(std::ptr::NonNull::dangling())
    }
}

impl<T: Clone> Clone for RatShared<T> {
    #[inline(always)]
    fn clone(&self) -> Self {
        if !self.rat_is_empty() {
            if RAT_USES_DEEPCOPY && RAT_COPIED.with(|c| c.borrow().is_some()) {
                return self.rat_deep_clone();
            }
            let count = unsafe { &self.0.as_ref().count };
            count.set(count.get() + 1);
        }
        RatShared(self.0)
    }
}

impl<T> Drop for RatShared<T> {
    #[inline(always)]
    fn drop(&mut self) {
        if self.rat_is_empty() {
            return;
        }
        let count = unsafe { &self.0.as_ref().count };
        count.set(count.get() - 1);
        if count.get() == 0 {
            rat_free(self.0);
        }
    }
}

/// Objects that are free, and how to drop them.
type RatFreeList = Vec<(*mut (), unsafe fn(*mut ()))>;

std::thread_local! {
    static RAT_FREE_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static RAT_FREE_LATER: std::cell::RefCell<RatFreeList> = const { std::cell::RefCell::new(Vec::new()) };
    /// During `copy.deepcopy`: the objects that are copied already, and their copies.
    static RAT_COPIED: std::cell::RefCell<Option<std::collections::HashMap<usize, usize>>> = const { std::cell::RefCell::new(None) };
}

unsafe fn rat_drop_object<T>(object: *mut ()) {
    drop(std::boxed::Box::from_raw(object as *mut RatSharedObject<T>));
}

/// Freeing the first node of a list frees all of them. A long one would need too much stack, so
/// after some steps the rest waits until those are done.
#[inline(never)]
fn rat_free<T>(object: std::ptr::NonNull<RatSharedObject<T>>) {
    let object = object.as_ptr() as *mut ();
    let depth = RAT_FREE_DEPTH.try_with(|d| d.replace(d.get() + 1)).unwrap_or(1);
    if depth > 50 {
        RAT_FREE_LATER.with(|l| l.borrow_mut().push((object, rat_drop_object::<T>)));
    } else {
        unsafe { rat_drop_object::<T>(object) };
        if depth == 0 {
            while let Some((object, free)) = RAT_FREE_LATER.try_with(|l| l.borrow_mut().pop()).ok().flatten() {
                unsafe { free(object) };
            }
        }
    }
    let _ = RAT_FREE_DEPTH.try_with(|d| d.set(depth));
}

impl<T: Clone> RatShared<T> {
    #[inline(never)]
    fn rat_deep_clone(&self) -> Self {
        rat_stack_check();
        let own = self.0.as_ptr() as usize;
        let known = RAT_COPIED.with(|c| c.borrow().as_ref().and_then(|m| m.get(&own).copied()));
        if let Some(copy) = known {
            let copy = copy as *mut RatSharedObject<T>;
            // SAFETY: the copy is there until the end, because it is counted once more.
            unsafe {
                let count = &*std::ptr::addr_of!((*copy).count);
                count.set(count.get() + 1);
                return RatShared(std::ptr::NonNull::new_unchecked(copy));
            }
        }
        let copy = std::boxed::Box::leak(std::boxed::Box::new(std::mem::MaybeUninit::<RatSharedObject<T>>::uninit()));
        let copy = copy.as_mut_ptr();
        // SAFETY: the parts are written before anything reads them. If a part can't be copied, the
        // copy is never freed.
        unsafe {
            std::ptr::addr_of_mut!((*copy).count).write(std::cell::Cell::new(1));
            std::ptr::addr_of_mut!((*copy).is_shown).write(std::cell::Cell::new(false));
            RAT_COPIED.with(|c| c.borrow_mut().as_mut().map(|m| m.insert(own, copy as usize)));
            let value = (**self).clone();
            std::ptr::addr_of_mut!((*copy).value).write(std::cell::UnsafeCell::new(value));
            RatShared(std::ptr::NonNull::new_unchecked(copy))
        }
    }
}

/// `copy.deepcopy(x)`
fn rat_deepcopy<T: Clone>(x: &T) -> T {
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            RAT_COPIED.with(|c| *c.borrow_mut() = None);
        }
    }
    RAT_COPIED.with(|c| *c.borrow_mut() = Some(Default::default()));
    let _done = Done;
    x.clone()
}

/// `copy.copy(x)`
trait RatCopy {
    fn rat_copy(&self) -> Self;
}

impl<T: Clone> RatCopy for RatShared<T> {
    fn rat_copy(&self) -> Self {
        rat_share((**self).clone())
    }
}

impl<T: Clone> RatCopy for Option<RatShared<T>> {
    fn rat_copy(&self) -> Self {
        self.as_ref().map(|x| x.rat_copy())
    }
}

impl<T> std::fmt::Debug for RatShared<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:p}", self.0)
    }
}

/// Which object it is, for `is`.
trait RatSameId {
    fn rat_id(&self) -> usize;
}

impl<T> RatSameId for RatShared<T> {
    #[inline(always)]
    fn rat_id(&self) -> usize {
        self.0.as_ptr() as usize
    }
}

impl<T> RatSameId for Option<RatShared<T>> {
    #[inline(always)]
    fn rat_id(&self) -> usize {
        self.as_ref().map_or(0, |x| x.rat_id())
    }
}

#[inline(always)]
fn rat_same_id<T: RatSameId>(x: &T) -> usize {
    x.rat_id()
}
