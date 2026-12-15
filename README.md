# ukey

Bộ gõ tiếng Việt cho **KDE Plasma Wayland**, viết lại bằng Rust theo hướng đơn giản:
một tiến trình chạy bằng quyền người dùng, do KWin tự khởi động qua giao thức `zwp_input_method_v1`.
Không kernel module, không daemon root, không layout XKB riêng, không cần chạy IBus/Fcitx.
Cũng chạy được trên Sway, Hyprland, labwc… (`zwp_input_method_v2`).

Không dùng `unsafe` (`#![forbid(unsafe_code)]` ở mọi crate).

## Cấu trúc

```
crates/
  ukey-engine/   Telex/VNI thuần Rust, không I/O, có test
  ukey/src/
    main.rs        khởi động các frontend theo cấu hình
    config.rs      đọc/ghi ~/.config/ukey/config.toml
    state.rs       trạng thái dùng chung (V/E, cấu hình, cửa sổ đang focus)
    core/          phần dùng chung: phím → chữ cho một ô (session), phím chuyển V/E, gõ tắt
    frontend/      mỗi đường đưa phím vào và chữ ra là một thư mục
      wayland/     app Wayland: mod.rs (lõi gõ) + v1.rs (KWin) + v2.rs (wlroots)
                   + keys.rs (xkb) + direct.rs, verify.rs (gõ trực tiếp)
      fcitx5/      giả làm fcitx5 trên D-Bus
      fcitx4/      giả làm fcitx 4 trên D-Bus
      ibus/        giả làm portal của IBus trên D-Bus
      xim/         server XIM cho app X11
      bus.rs       phần chung của các frontend D-Bus
    ui/            icon khay, KWin script theo dõi cửa sổ
  ukey/examples/xim_probe.rs   client XIM để thử server XIM đang chạy
data/ukey.desktop            để KWin liệt kê ukey trong mục Virtual Keyboard
data/config.example.toml     cấu hình mẫu có chú thích
PKGBUILD                     đóng gói cho Arch/CachyOS
```

## Build và thử

```bash
cargo test
cargo run -p ukey-engine --example try -- "tieengs vieetj"
cargo build --release
```

## Cài đặt

Trên Arch/CachyOS, đóng gói thẳng từ thư mục này:

```bash
makepkg -si
```

Hoặc cài tay vào thư mục người dùng (`~/.local/bin` phải có trong `PATH` của phiên Plasma):

```bash
install -Dm755 target/release/ukey ~/.local/bin/ukey
install -Dm644 data/ukey.desktop ~/.local/share/applications/ukey.desktop
```

Sau đó mở **System Settings → Keyboard → Virtual Keyboard**, chọn **ukey**, bấm **Apply**.
Icon V/E sẽ hiện ở khay hệ thống.

- Bấm trái vào icon hoặc nhấn rồi thả **Ctrl+Shift** để đổi V/E (có thể đổi sang Alt+Z trong menu).
- Cấu hình ở `~/.config/ukey/config.toml` (mẫu có chú thích: `data/config.example.toml`),
  phần lớn sửa được từ menu chuột phải của icon.
- Xem log: `journalctl --user -f`.
- `ukey --diagnose`: kiểm tra file cấu hình và KWin script (in ra app đang focus), chạy được ngoài KWin.

Chạy `ukey` trực tiếp trong terminal sẽ báo lỗi: KWin chỉ cấp giao thức input method
cho tiến trình mà nó tự khởi động.

### Sway, Hyprland, labwc… (wlroots)

Các compositor này cấp `zwp_input_method_v2` cho bất kỳ client nào, nên chỉ cần chạy ukey sau khi
compositor khởi động, ví dụ `exec ukey` trong cấu hình Sway hoặc `exec-once = ukey` của Hyprland.
ukey tự nhận ra giao thức: có v1 (KWin) thì dùng v1, không thì dùng v2. Phím không dùng và phím
BackSpace ukey tự gửi đi qua một bàn phím ảo (`zwp_virtual_keyboard_v1`), nên compositor phải có cả
giao thức đó (wlroots có sẵn). Nếu đã có bộ gõ khác (fcitx5, ibus…) giữ input method, ukey báo lỗi
và thoát.

## Cách đưa chữ vào ứng dụng

Trên KDE mọi thứ đi qua `zwp_input_method_context_v1`; KWin chuyển tiếp sang `text-input-v3` của
ứng dụng (wlroots: `zwp_input_method_v2`, cùng cách làm bên dưới).
Không có `sleep`: mọi chỗ phải chờ đều chờ app xác nhận qua `surrounding_text`.

- **Gõ trực tiếp** (mặc định): chữ được chốt ngay. Khi từ đổi (`tiêng` → `tiếng`), ukey chỉ thay phần
  đuôi khác nhau: gửi 3 phím BackSpace xóa `êng` rồi `commit_string` chèn `ếng`.
  - Xóa bằng phím BackSpace (`delete-method = "backspace"`, học từ ArecaIME) vì app nào cũng xử lý nó như
    người dùng tự bấm. `delete_surrounding_text` thì có app bỏ qua mà vẫn báo `surrounding_text` như đã
    xóa: terminal trong VSCode (xterm.js) xóa chữ trong textarea ẩn nhưng không gửi xuống shell, Konsole
    thì bỏ qua hẳn. Shift/Ctrl đang giữ được nhả tạm trong lúc gửi BackSpace.
    `delete-method = "surrounding"` để quay về cách cũ.
  Trước khi xóa, ukey **xác nhận** chữ ngay trước con trỏ (theo `surrounding_text` app gửi lại) đúng là
  chữ nó đã gửi. Phím mới nằm trong hàng đợi, vòng lặp chính `poll` socket Wayland có hạn giờ (150 ms)
  tới khi app xác nhận.
  - App trả lời nhưng không chứa chữ vừa gửi, hoặc không trả lời: không xóa gì, riêng ô đó chuyển sang
    preedit tới khi rời ô. Các ô khác trong app vẫn gõ trực tiếp; lần sau vào lại ô đó thì thử lại từ đầu
    (từ đầu tiên có thể hỏng). App nào ô nào cũng lỗi (LibreOffice) thì thêm vào `preedit-apps`.
  - Chữ đã xác nhận nhưng sau đó con trỏ đi chỗ khác (bấm chuột): bỏ từ cũ, phím mới bắt đầu từ mới.
  - Gợi ý tự hoàn thành (ô tìm kiếm, thanh địa chỉ của Chromium/Electron): app chọn sẵn phần gợi ý ngay
    sau chữ vừa gõ. ukey nhận ra hình dạng này (học từ ArecaIME). Khi cần sửa chữ, nó gõ marker `·` đè lên
    gợi ý, chờ app xác nhận rồi xóa marker cùng phần đuôi cũ. Phím kết thúc từ (dấu cách…) được giữ lại
    tới khi đổi chữ xong.
  - Ô URL (thanh địa chỉ) vẫn gõ tiếng Việt vì nó cũng là ô tìm kiếm. Gợi ý trong ô này có thể không hiện
    trong `surrounding_text`, nên lần nào cần xóa cũng gõ marker trước.
  - Ô tự báo là terminal (`content_type` purpose terminal: foot, terminal GTK4…) dùng preedit ngay từ đầu.
    Konsole không báo cái này. Nhận diện theo vai trò AT-SPI như ArecaIME cần bật accessibility cho mọi
    app, nên ukey không làm.
- **Preedit**: từ đang gõ nằm trong vùng gạch chân, chốt bằng `commit_string` khi hết từ.
  Tự dùng khi ứng dụng không gửi `surrounding_text`, hoặc khi cửa sổ đang focus khớp `preedit-apps`
  (mặc định trống, tự thêm app cần preedit).

Để biết cửa sổ nào đang focus, ukey nạp một KWin script nhỏ qua D-Bus (`org.kde.KWin /Scripting`).
Script báo `resourceClass` và tiêu đề cửa sổ về D-Bus service `io.github.ukey`.
Tắt bằng `window-tracking = false` nếu không muốn; khi đó chỉ còn dự phòng theo `surrounding_text`.

## App X11 và app dùng module fcitx5

KWin chỉ chuyển phím cho ukey khi app dùng text-input của Wayland. App X11 (chạy qua XWayland, ví dụ
OnlyOffice) và app đặt `GTK_IM_MODULE`/`QT_IM_MODULE=fcitx` thì gửi phím qua D-Bus tới fcitx5.
ukey giả làm fcitx5: nhận tên `org.fcitx.Fcitx5` (và `org.freedesktop.portal.Fcitx`) trên session bus,
nên module `fcitx5-gtk`/`fcitx5-qt` có sẵn trong app nói chuyện thẳng với ukey. Cần cài `fcitx5-gtk`
(GTK3/GTK4) hoặc `fcitx5-qt` (Qt5/Qt6), nhưng **không chạy** fcitx5: hai bên giành cùng một tên.
Nếu fcitx5 lỡ chạy trước (autostart, D-Bus activation), ukey xếp hàng chờ và tự nhận tên khi fcitx5
thoát. Nên tắt autostart của fcitx5 bằng một file ghi đè:

```bash
printf '[Desktop Entry]\nType=Application\nName=Fcitx 5\nExec=/usr/bin/fcitx5\nHidden=true\n' > ~/.config/autostart/org.fcitx.Fcitx5.desktop
```

Kiểm tra ai đang giữ tên: `busctl --user status org.fcitx.Fcitx5 | grep Comm`.

Ở đường này ukey luôn dùng preedit. Theo cách của fcitx5: app báo `Reset` (con trỏ nhảy) thì bỏ từ
đang gõ; mất focus thì chốt từ nếu app nhận được (cờ `ClientUnfocusCommit`). Tắt bằng
`fcitx-frontend = false` nếu muốn để fcitx5 thật phục vụ các app đó.

## App dùng module fcitx 4 hoặc IBus

Cùng cách trên, ukey còn giả làm:

- **fcitx 4**: tên `org.fcitx.Fcitx-<số display>` (số lấy từ `DISPLAY`, thường là 0), cho app còn
  nạp module `fcitx-gtk`/`fcitx-qt5` của fcitx 4 (app đóng gói cũ). Tắt bằng `fcitx4-frontend = false`.
- **Portal của IBus**: tên `org.freedesktop.portal.IBus`, cho app flatpak dùng module IBus (flatpak
  chỉ thấy portal, không thấy ibus-daemon). App thường cũng đi đường này nếu chạy với
  `GTK_IM_MODULE=ibus IBUS_USE_PORTAL=1` (cần cài module IBus cho GTK/Qt). Đừng chạy ibus-daemon cùng
  lúc. Tắt bằng `ibus-frontend = false`.

Kiểm tra ai đang giữ tên: `busctl --user status org.freedesktop.portal.IBus | grep Comm`.

## App X11 chỉ biết XIM

App X11 không có module GTK/Qt của fcitx5 (Java/JetBrains, Wine, xterm, Tk…) tìm server XIM theo
`XMODIFIERS=@im=fcitx`. ukey làm server XIM tên `fcitx` trên XWayland (thư viện `xim` + `x11rb`, thuần Rust):

- App tự vẽ preedit (kiểu on-the-spot): chữ đang gõ là preedit, hết từ thì commit.
- App không vẽ preedit (over-the-spot, root): gõ trực tiếp. Chữ commit ngay, sửa chữ bằng cách gửi trả
  app phím BackSpace giả rồi commit phần mới (`tieengs` → `t i e ⌫ ê n g ⌫⌫⌫ ếng`).

Tắt bằng `xim-frontend = false`. Thử server đang chạy:

```bash
XMODIFIERS=@im=fcitx cargo run --example xim_probe -- nothing "tieengs "
```

Hoặc chạy riêng các frontend D-Bus và XIM, không cần compositor (đã dừng ukey chính, hoặc trong một
session bus riêng bằng `dbus-run-session`): `ukey --no-wayland`.

## Gõ tắt

Khai báo trong bảng `[macros]` của file cấu hình, bung ra khi gõ dấu cách hoặc dấu câu:

```toml
[macros]
vn = "Việt Nam"
```

`vn` → "Việt Nam", `Vn` → "Việt Nam", `VN` → "VIỆT NAM".

## Hạn chế hiện tại

- Gõ trực tiếp: mỗi phím chờ app xác nhận phím trước (thường vài mili giây). Bấm chuột sang chỗ khác
  giữa một từ thì từ đó không sửa tiếp được nữa (gõ tiếp sẽ bắt đầu từ mới).
- Preedit: chuyển cửa sổ khi đang gõ dở một từ có thể làm mất từ đó.
- Giữ phím chữ/Backspace khi đang soạn từ không tự lặp.
- XIM gõ trực tiếp không kiểm tra được chữ trước con trỏ: bấm chuột sang chỗ khác giữa một từ mà app
  không báo reset thì lần sửa kế tiếp có thể xóa nhầm.
- Chromium/Electron chạy Wayland mà chưa bật `--enable-wayland-ime` không nhận được chữ.
- Đổi `fcitx-frontend`, `fcitx4-frontend`, `ibus-frontend`, `xim-frontend`, `window-tracking`,
  `log-level` cần khởi động lại ukey.
- Wayland v2 (Sway, Hyprland…) mới thử bằng test, chưa thử trên compositor thật.
- Sửa tay `config.toml` lúc ukey đang chạy: có hiệu lực khi đổi gì đó trên menu khay hoặc khởi động
  lại ukey. Menu khay chỉ ghi lại khóa vừa đổi, giữ nguyên chú thích và phần sửa tay.
- Từ tiếng Anh trùng một âm tiết tiếng Việt hợp lệ không khôi phục được (`Rust` → `Rút`).
- Chưa có cửa sổ cấu hình đồ họa: dùng menu icon và file TOML.
