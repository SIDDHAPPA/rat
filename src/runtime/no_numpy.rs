/// Without Rat's own `numpy`, there are no numbers out of arrays.
type RatNum = std::convert::Infallible;
fn rat_num_repr(x: &RatNum) -> String { match *x {} }
fn rat_num_text(x: &RatNum) -> String { match *x {} }
fn rat_num_class(x: &RatNum) -> &'static str { match *x {} }
fn rat_num_is_a(x: &RatNum, _: &str) -> bool { match *x {} }
fn rat_num_number(x: &RatNum) -> Option<f64> { match *x {} }
fn rat_num_whole(x: &RatNum) -> Option<i64> { match *x {} }
fn rat_num_float(x: &RatNum) -> Option<&f64> { match *x {} }
