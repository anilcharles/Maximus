# Measures DLSS Frame Generation in Maximus on a rented RTX 5070 Ti. Run at the top of a checkout that has it.
exec 2>&1
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
img(){ echo "@@IMG $1"; base64 -w 496 "$2"; echo "@@ENDIMG"; }
small(){ convert "$2" -resize 1280x -quality 85 /tmp/small.jpg && img "$1" /tmp/small.jpg; }
echo "@@FRAMEJOB $(git log -1 --format='%h %s')"; date
nvidia-smi --query-gpu=name,driver_version,clocks.max.graphics,power.limit --format=csv
echo "@@NGX"; ldconfig -p | grep -i ngx || { echo "@@NONGX"; exit 1; }
apt-get install -y -qq --no-install-recommends libclang-dev clang git ca-certificates imagemagick python3 python3-pil >/dev/null
timeout 400 ./get-dlss.sh || exit 1
export DLSS_SDK=$PWD/target/dlss VULKAN_SDK=$PWD/target/dlss/vulkan
echo "@@BUILD"; date
cargo build --locked --release --features dlss 2>&1 | tail -3
M=target/release/maximus; [ -x $M ] || exit 1
echo "@@START"; RUST_LOG=maximus=info,warn timeout 120 $M --gpu-info 2>&1 | tee /tmp/info | head -6
grep -q "DLSS is there" /tmp/info || { echo "@@NODLSS"; exit 1; }
echo "@@TESTS"; date
export MAXIMUS_TEST_PICTURES=/root/out/tests; mkdir -p $MAXIMUS_TEST_PICTURES
RUST_LOG=warn timeout 900 cargo test --locked --release --features dlss -- --ignored --nocapture --test-threads=1 made_up_pictures 2>&1 | grep -v Compiling | tail -60
for n in outdoor-1-of-2 indoor-1-of-2 outdoor-3-of-6 indoor-3-of-6; do for k in made-up real; do [ -f $MAXIMUS_TEST_PICTURES/$n-$k.png ] && small "$n-$k" $MAXIMUS_TEST_PICTURES/$n-$k.png; done; done
echo "@@SCENE"; python3 docs/forest.py 2>&1 | tail -2
B=high+dlss+scale67
W="high-upscaling+scale100,$B,$B+frames2,$B+frames3,$B+frames4,$B+frames5,$B+frames6,$B+voxeltrees,$B+voxeltrees+frames2,$B+voxeltrees+frames4,$B+voxeltrees+frames6"
S="outdoor,target/forest/forest.json"
echo "@@BENCH1440"; RUST_LOG=warn timeout 1200 $M --bench --scene "$S" --with "$W" --size 2560x1440 --out /root/out/1440 2>&1 | tail -90
echo "@@BENCH2160"; RUST_LOG=warn timeout 900 $M --bench --quick --scene "$S" --with "$W" --size 3840x2160 --out /root/out/2160 2>&1 | tail -90
echo "@@SHARPER (DLSS now reads finer images of materials)"
RUST_LOG=warn timeout 300 cargo test --locked --release --features dlss -- --ignored --nocapture --test-threads=1 upscaling_looks_like 2>&1 | grep -E "dlss|test result|panicked"
echo "@@WINDOW (may not work without a screen, then it doesn't matter)"
apt-get install -y -qq --no-install-recommends xvfb libxkbcommon-x11-0 libx11-xcb1 libxcursor1 libxi6 libxrandr2 x11-utils >/dev/null 2>&1
Xvfb :7 -screen 0 1920x1080x24 >/dev/null 2>&1 & X=$!; sleep 2
for W in high+dlss+scale67 high+dlss+scale67+frames2 high+dlss+scale67+frames4; do
  DISPLAY=:7 RUST_LOG=maximus=info,warn timeout 40 $M --scene outdoor --with $W > /tmp/window.txt 2>&1 & sleep 25
  DISPLAY=:7 import -window root /tmp/window.png && small "window-$W" /tmp/window.png; wait %2 2>/dev/null || sleep 16; grep -iE "error|warn|panic|DLSS" /tmp/window.txt | head -5
done; kill $X
echo "@@FRAMEDONE"; date
