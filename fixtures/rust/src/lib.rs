pub mod greeting;

pub fn welcome() -> String {
    let name = "😀 Привет";
    greeting::greet(name)
}
