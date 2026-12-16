// Home module: three helpers that form one concern, each building on the last. The
// destination an envious unit in another file should move to.

pub fn base(x: i32) i32 {
    return x + 1;
}

pub fn scale(x: i32) i32 {
    return base(x) * 2;
}

pub fn shift(x: i32) i32 {
    return scale(x) + base(x);
}
