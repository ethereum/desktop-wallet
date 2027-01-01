# edw-qr

Shows a QR code in the terminal and reads one with the computer's camera.

## Example

```rust,no_run
# fn main() -> Result<(), edw_qr::QrError> {
println!("{}", edw_qr::render(b"hello")?);
let reply = edw_qr::scan()?;
# Ok(())
# }
```
