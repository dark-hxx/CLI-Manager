mod catalog;
mod menu;
mod sheet;
mod sprite;
mod surface;
#[cfg(test)]
mod tests;
mod window;

fn main() -> std::io::Result<()> {
    window::run()
}
