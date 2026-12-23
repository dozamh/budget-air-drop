# Budget Air Drop

Send photos, videos, files and text between an iPhone and a Windows PC over your own Wi-Fi. There is nothing to install on the phone: it uses a page in the web browser.

![The Budget Air Drop window](app/assets/screenshot.png)

## Download

1. Get **Budget-Air-Drop-Portable.zip** from the [latest release](https://github.com/dozamh/budget-air-drop/releases/latest).
2. Unzip it anywhere, such as your desktop or a USB stick.
3. Open `Budget Air Drop.exe`.

The program isn't code-signed, so Windows may warn you the first time you open it. If Windows asks about the firewall, choose **Allow** for private networks, or your phone won't be able to connect.

## How to use it

**Connect:** put the PC and iPhone on the same Wi-Fi, point the iPhone's Camera at the QR code and tap the link.

**iPhone to PC:** tap *Choose photos or files*. They land in the folder shown in the app, which you can change.

**PC to iPhone:** drop files on the window, or press Ctrl+V to send what you copied. They show up on the phone under *From the PC*.

**No camera?** Click *No camera? Use a code*, then type the address and 6-digit code into a browser on any device on the same network. A code stops working after 10 minutes or 8 wrong tries.

You can also have the app ask before it saves each file.

### If the phone can't open the page

- Check that both devices are on the same Wi-Fi, and not a guest network.
- Allow the app through the Windows firewall on private networks.
- If the PC has several networks, pick another one in the app.
- Keep the app's window open while sending.

## Good to know

- Files go directly between your devices, not through a cloud service.
- The normal link is plain `http`, so transfers are not encrypted. Use it on a network you trust.
- Anyone on your network who has the link can send files and see what you are sharing. Treat it like a password.
- Saving videos straight to Photos needs the app's secure link. The iPhone shows a certificate warning for it, because the certificate is made on your own PC.
- It doesn't use Apple's AirDrop or Bluetooth.

## Build it yourself

You need [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```powershell
cd app
cargo run --release
```

To run the tests, use `cargo test`. To make the portable folder and zip in `app\dist`, run `.\make-portable.ps1`.

## License

[MIT](LICENSE). Not affiliated with or endorsed by Apple. AirDrop and iPhone are trademarks of Apple Inc.
