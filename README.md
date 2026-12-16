# ukey

Bộ gõ tiếng Việt cho **KDE Plasma Wayland**, viết lại bằng Rust theo hướng đơn giản:
một tiến trình chạy bằng quyền người dùng, do KWin tự khởi động qua giao thức `zwp_input_method_v1`.
Không kernel module, không daemon root, không layout XKB riêng, không cần chạy IBus/Fcitx.
Cũng chạy được trên Sway, Hyprland, labwc… (`zwp_input_method_v2`).

Không dùng `unsafe` (`#![forbid(unsafe_code)]` ở mọi crate).

## Cấu trúc

```
crates/
  ukey-engine/   Telex/VNI thuần Rust (bamboo-core như ArecaIME), không I/O, có test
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

## Bộ gõ

`ukey-engine` là bản port sang Rust của [bamboo-core](https://github.com/BambooEngine/bamboo-core)
(MIT, xem `crates/ukey-engine/LICENSE-BAMBOO`), lõi mà ArecaIME dùng, cộng thẳng vào engine các xử
lý Areca đặt trong `bamboo-bridge`:

- Telex là Telex 2 như Areca: `w` đứng một mình ra `ư`, `[` `]` ra `ơ` `ư`, `{` `}` ra `Ơ` `Ư`.
- Khôi phục ngay lúc gõ: chữ có dấu mà không còn có thể là tiếng Việt thì hiện lại đúng các phím đã
  gõ (`windows`, `awbc`), không đợi hết từ. Chữ không có dấu thì giữ nguyên: `tesst` ra `test`.
- Xóa lùi một từ đã khôi phục mà phần còn lại gõ lại được thành tiếng Việt thì gõ lại (`awbc` xóa
  hai lần thành `ă`).
- Hết từ mà chữ có dấu sai chính tả thì trả về đúng các phím đã gõ.

`tests/data/areca_cases.tsv` là kết quả từng phím của engine Go thật của Areca cho 5054 chuỗi phím
(1000 từ của Unikey, từ tiếng Anh, chuỗi ngẫu nhiên có xóa lùi, Telex và VNI, hai kiểu đặt dấu);
`tests/areca.rs` đòi ukey khớp từng phím.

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
Không có `sleep`: chỗ nào phải chờ thì vòng lặp chính `poll` socket Wayland có hạn giờ, phím mới nằm
trong hàng đợi, không mất phím.

Mặc định ở mọi đường (Wayland, fcitx5, fcitx 4, IBus, XIM) có hai cách dưới đây. Riêng app trong
`preedit-apps` (mặc định LibreOffice) luôn dùng preedit, và trên Wayland app trong
`surrounding-delete-apps` (mặc định Firefox) xóa bằng `delete_surrounding_text` cùng lần commit với
chữ mới (không BackSpace, không marker, kể cả ô URL). Lệnh xóa chỉ gửi khi app đã báo lại
`surrounding_text` có đúng chữ đã gửi ngay trước con trỏ; chưa khớp thì chờ (phím mới xếp hàng), quá
150 ms vẫn chưa khớp hoặc ô không gửi `surrounding_text` thì lần đó xóa bằng BackSpace.

- **Gõ trực tiếp**, mọi ô trừ terminal: chữ được chốt ngay. Khi từ đổi (`tiêng` → `tiếng`),
  ukey chỉ thay phần đuôi khác nhau: gửi 3 phím BackSpace xóa `êng` rồi `commit_string` chèn `ếng`.
  - Xóa bằng phím BackSpace (học từ ArecaIME) vì app nào cũng xử lý nó như người dùng tự bấm. Không
    dùng `delete_surrounding_text`: có app bỏ qua mà vẫn báo `surrounding_text` như đã xóa (terminal
    trong VSCode, Konsole). Shift/Ctrl đang giữ được nhả tạm trong lúc gửi BackSpace.
  - Không chờ app xác nhận trước khi xóa. `surrounding_text` chỉ quyết định chèn chữ mới lúc nào:
    - App đã báo lại `surrounding_text` sau lần gửi trước, và chữ ngay trước con trỏ đúng là chữ đã gửi
      (app theo kịp): chèn liền sau BackSpace.
    - Không thì (ô không gửi `surrounding_text`, app chưa kịp báo lại, hoặc báo sai) chèn sau BackSpace
      cuối 20 ms (`backspace-wait-ms`). LibreOffice và nhiều app khác áp chữ commit ngay
      khi nhận nhưng xếp hàng phím: gửi liền thì BackSpace xóa luôn chữ mới, ra chữ không dấu.
      Phím gõ tiếp và phím kết thúc từ (dấu cách…) đợi tới khi chèn xong.
  - Ô URL (thanh địa chỉ) vẫn gõ tiếng Việt vì nó cũng là ô tìm kiếm. App chọn sẵn phần gợi ý tự hoàn
    thành ngay sau chữ vừa gõ, và gợi ý có thể không hiện trong `surrounding_text`. Phím BackSpace đầu
    tiên sẽ chỉ xóa gợi ý, nên lần nào cần xóa ukey cũng gõ marker `·` đè lên trước, rồi xóa marker cùng
    phần đuôi cũ (học từ ArecaIME). Các ô khác không dùng marker.
  - Ô tự báo là terminal (`content_type` purpose terminal: foot, terminal GTK4…) dùng preedit.
    Konsole không báo cái này. Nhận diện theo vai trò AT-SPI như ArecaIME cần bật accessibility cho mọi
    app, nên ukey không làm.
- **Preedit**, ô terminal và app trong `preedit-apps`: từ đang gõ nằm trong vùng gạch chân, chốt bằng `commit_string` khi
  hết từ.

Để biết app đang focus (cho `preedit-apps`, `surrounding-delete-apps` và để log ghi tên app), ukey nạp một KWin script nhỏ qua D-Bus
(`org.kde.KWin /Scripting`). Script báo `resourceClass` và tiêu đề cửa sổ về D-Bus service
`io.github.ukey`. Tắt bằng `window-tracking = false` nếu không muốn.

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

Ở đường này ukey gõ y như trên: BackSpace giả gửi bằng tín hiệu `ForwardKey`, chữ bằng
`CommitString`; app gửi `SetSurroundingText` khớp thì chèn liền, không thì chờ 20 ms (lúc chờ, ukey
chưa trả lời `ProcessKeyEvent`, nên phím sau của ô đó xếp hàng). Ô URL (cờ `Url`) có marker, ô terminal
(cờ `Terminal`) dùng preedit. App báo `Reset` (con trỏ nhảy) thì bỏ từ đang gõ, không xóa gì. Tắt
bằng `fcitx-frontend = false` nếu muốn để fcitx5 thật phục vụ các app đó.

App X11 (chạy trên XWayland, module báo display `x11:`) thì sửa chữ bằng phím XTEST (xem
[Gõ bằng phím XTEST](#gõ-bằng-phím-xtest)).

## App dùng module fcitx 4 hoặc IBus

Cùng cách trên, ukey còn giả làm:

- **fcitx 4**: tên `org.fcitx.Fcitx-<số display>` (số lấy từ `DISPLAY`, thường là 0), cho app còn
  nạp module `fcitx-gtk`/`fcitx-qt5` của fcitx 4 (app đóng gói cũ). Tắt bằng `fcitx4-frontend = false`.
- **Portal của IBus**: tên `org.freedesktop.portal.IBus`, cho app flatpak dùng module IBus (flatpak
  chỉ thấy portal, không thấy ibus-daemon). App thường cũng đi đường này nếu chạy với
  `GTK_IM_MODULE=ibus IBUS_USE_PORTAL=1` (cần cài module IBus cho GTK/Qt). Đừng chạy ibus-daemon cùng
  lúc. Tắt bằng `ibus-frontend = false`.

Hai đường này gõ như fcitx5 (`ForwardKey`/`ForwardKeyEvent` cho BackSpace). IBus: ukey không xin
`surrounding_text`, nên lần sửa nào cũng chờ 20 ms; ô terminal (purpose terminal) dùng preedit.

Kiểm tra ai đang giữ tên: `busctl --user status org.freedesktop.portal.IBus | grep Comm`.

## App X11 chỉ biết XIM

App X11 không có module GTK/Qt của fcitx5 (Java/JetBrains, Wine, xterm, Tk…) tìm server XIM theo
`XMODIFIERS=@im=fcitx`. ukey làm server XIM tên `fcitx` trên XWayland (thư viện `xim` + `x11rb`, thuần Rust):

- Kiểu nào cũng gõ trực tiếp (XIM không cho biết ô nào là terminal hay URL): chữ commit ngay, sửa chữ
  bằng cách gửi trả app phím BackSpace giả rồi commit phần mới (`tieengs` → `t i e ⌫ ê n g ⌫⌫⌫ ếng`).
  XIM không có `surrounding_text`, nên phần mới luôn chờ 20 ms sau BackSpace cuối. Đường XIM không dùng
  XTEST.

Tắt bằng `xim-frontend = false`. Thử server đang chạy:

```bash
XMODIFIERS=@im=fcitx cargo run --example xim_probe -- nothing "tieengs "
```

Hoặc chạy riêng các frontend D-Bus và XIM, không cần compositor (đã dừng ukey chính, hoặc trong một
session bus riêng bằng `dbus-run-session`): `ukey --no-wayland`.

## Gõ bằng phím XTEST

App X11 chạy trên XWayland qua module fcitx5 (báo display `x11:`): BackSpace giả rồi commit thì hai
thứ đi hai đường khác nhau tới app, app có thể áp chữ trước khi xử lý BackSpace (ra chữ không dấu). Với
các app này ukey gõ **cả BackSpace lẫn chữ mới bằng phím thật qua XTEST**: chúng nằm chung hàng đợi
phím của X server, app nhận đúng thứ tự, không phải chờ. App XIM không đi đường này.

- Chữ không có trên bàn phím (chữ có dấu…) được gán tạm vào keycode trống của XWayland (thường còn
  chừng 15 cái), giữ lại để dùng lần sau. Chỉ đổi bảng phím của XWayland: keymap của KDE không đổi,
  app Wayland không bị ảnh hưởng.
- Phím XTEST tới app rồi app lại chuyển cho ukey; ukey nhận ra keycode của mình và trả nguyên cho app.
  Phím người dùng gõ trong lúc chờ các phím đó dội về được xếp hàng, xử lý sau.
- App không chuyển phím dội về sau 500 ms, hoặc thiếu keycode trống: ô đó quay về BackSpace giả.

Tắt bằng `xtest = false`.

## Gõ tắt

Khai báo trong bảng `[macros]` của file cấu hình, bung ra khi gõ dấu cách hoặc dấu câu:

```toml
[macros]
vn = "Việt Nam"
```

`vn` → "Việt Nam", `Vn` → "Việt Nam", `VN` → "VIỆT NAM".

## Hạn chế hiện tại

- Gõ trực tiếp không kiểm tra chữ trước con trỏ trước khi xóa: bấm chuột sang chỗ khác giữa một từ mà
  app không báo reset thì lần sửa kế tiếp có thể xóa nhầm.
- Ô URL mà app không báo là URL thì không có marker: gợi ý tự hoàn thành có thể nuốt phím BackSpace
  đầu tiên.
- Preedit (ô terminal): chuyển cửa sổ khi đang gõ dở một từ có thể làm mất từ đó.
- Giữ phím chữ/Backspace khi đang soạn từ không tự lặp.
- XIM gõ trực tiếp không kiểm tra được chữ trước con trỏ: bấm chuột sang chỗ khác giữa một từ mà app
  không báo reset thì lần sửa kế tiếp có thể xóa nhầm.
- Chromium/Electron chạy Wayland mà chưa bật `--enable-wayland-ime` không nhận được chữ.
- Đổi `fcitx-frontend`, `fcitx4-frontend`, `ibus-frontend`, `xim-frontend`, `window-tracking`,
  `log-level` cần khởi động lại ukey.
- Wayland v2 (Sway, Hyprland…) mới thử bằng test, chưa thử trên compositor thật.
- Sửa tay `config.toml` lúc ukey đang chạy: có hiệu lực khi đổi gì đó trên menu khay hoặc khởi động
  lại ukey. Menu khay chỉ ghi lại khóa vừa đổi, giữ nguyên chú thích và phần sửa tay.
- Từ tiếng Anh trùng một âm tiết tiếng Việt hợp lệ không khôi phục được (`Rust` → `Rút`). Từ có chữ
  hủy dấu ở giữa ra như Areca: `office` thành `ofice`, `coffee` thành `cofee` (gõ `offfice`,
  `cofffee`).
- Telex gõ `[` `]` ra `ơ` `ư` như Areca; muốn gõ ngoặc vuông thì chuyển sang tiếng Anh.
- Chưa có cửa sổ cấu hình đồ họa: dùng menu icon và file TOML.
