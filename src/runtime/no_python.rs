/// Without Python packages, no value is a Python object.
const RAT_PYTHON: bool = false;
const RAT_OBJECT_OWNER: &str = "";
impl RatAny {
    fn is_python(&self) -> bool { false }
}
fn rat_python(_: &str, _: &[&RatAny]) -> RatAny { RatAny::None }
fn rat_python_as(_: &RatAny, _: &str) -> Option<RatAny> { None }
