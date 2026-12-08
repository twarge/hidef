#!/bin/zsh
# SPDX-FileCopyrightText: 2026 Twarge LLC
# SPDX-License-Identifier: Apache-2.0
#
# Regenerates HighDeF's screenshots, light and dark, on the Mac and iPhone.
#
#   Scripts/screenshots.sh [-o <folder>] [--no-build] [--install] [iphone] [macos]
#
# Each run builds the app and captures every shot below in both appearances,
# showing the bundled demo file (Resources/Demo/demo.h5): on the Mac its /sine
# table plotted over its first second, on the iPhone its Contents (the tree of
# groups and datasets). With --install the images go into
# docs/screenshots/ as AVIF, where README.md (HighDeF's web page) shows them.
# `make screenshots` does that. Scripts/screenshots/kit.sh has the rest: the
# options, where files go, and what the Mac shots need. The launch arguments
# are in Sources/HiDeF/ScreenshotMode.swift.
#
# HighDeF-iPad.avif in docs/screenshots is still the hand-made one from the
# website: it is in landscape, and nothing turns a simulator without a window
# in Xcode 27 (simctl cannot, and iPadOS ignores an app's own request). When
# something can, add "ipad" here with IPAD="iPad Pro 13-inch (M5)" (2064x2752,
# the App Store's iPad size) and the iPhone's arguments; kit_frame already
# frames a landscape capture. For the same reason the iPhone shot is the
# Contents in portrait, where the website's old one was a plot in landscape:
# in portrait the plot's toolbar covers its title and legend, the labels under
# its x axis overlap, and a table has room for its row numbers only.
set -euo pipefail
cd "${0:A:h}/.."

APP=HighDeF
PLATFORMS=(iphone macos)
source Scripts/screenshots/kit.sh
kit_start "$@"

APPEARANCES=(light dark)
BUNDLE_ID=com.twarge.app.hidef
DEMO="HighDeF Demo.h5"                    # the name iOS gives its copy of the demo
DERIVED=build/ScreenshotsDerivedData
IPHONE="iPhone 17 Pro"                    # 1206x2622, the App Store's 6.3-inch size
MAC_WINDOW=1180x760                       # the app's default width

# shot name : object : view : x span, per platform. An empty name is the main
# shot, and an empty object leaves the iPhone on Contents. The names are the
# ones the website has used. A span of 1 second puts the x axis ticks on
# quarters, which the axis labels write exactly.
MAC_SHOTS=("Plot:/sine:plot:1")
IPHONE_SHOTS=(":::")

# The arguments that pick a shot: see Sources/HiDeF/ScreenshotMode.swift.
shot_arguments() {  # object view span
    print -rl -- -ScreenshotMode YES -HDFRelativeXAxisDisplay YES
    [[ -n $1 ]] && print -rl -- -ScreenshotSelect "$1"
    [[ -n $2 ]] && print -rl -- -ScreenshotView "$2"
    [[ -n $3 ]] && print -rl -- -ScreenshotXSpan "$3"
    return 0
}

# blank_capture <png>: true when the capture shows nothing below the status bar,
# as when the app was still starting when kit_settle gave up.
blank_capture() {
    (( $(magick "$1" -gravity south -crop 100%x88%+0+0 +repage \
        -format '%[fx:standard_deviation < 0.01]' info: 2>/dev/null) ))
}

if kit_wants iphone; then
    if (( KIT_BUILD )); then
        kit_step "Building for the iOS Simulator"
        make deps
        xcodebuild -project HiDeF.xcodeproj -scheme HiDeF -configuration Debug \
            -destination 'generic/platform=iOS Simulator' -derivedDataPath $DERIVED -quiet build
    fi
    kit_step "Preparing $APP Screenshots ($IPHONE)"
    udid=$(kit_sim "$IPHONE")
    kit_sim_install $udid $DERIVED/Build/Products/Debug-iphonesimulator/HighDeF.app
    # The app opens the demo itself once the launch screen is up, so give it
    # time before the screen counts as settled.
    KIT_SETTLE_DELAY=${KIT_SETTLE_DELAY:-6}
    for look in $APPEARANCES; do
        kit_sim_appearance $udid $look
        for entry in $IPHONE_SHOTS; do
            IFS=: read -r name object view span <<< "$entry"
            kit_step "iPhone $look ${name:-main}"
            # The app copies the demo into its Documents and opens it from there.
            # A launch on a busy Mac can outlast kit_settle, so a blank capture
            # gets two more tries.
            out=$(kit_name iPhone "$name" $look)
            for try in 1 2 3; do
                kit_sim_shot $udid $BUNDLE_ID "$out" "$IPHONE" -- \
                    "${(@f)$(shot_arguments "$object" "$view" "$span")}" \
                    -ScreenshotDemo YES -HDFThemePreference system
                blank_capture "$KIT_OUT/capture/$out" || break
                kit_warn "$out is blank; trying again"
            done
        done
    done
    xcrun simctl terminate $udid $BUNDLE_ID 2>/dev/null || true
    kit_sim_appearance $udid light
    xcrun simctl shutdown $udid 2>/dev/null || true
fi

if kit_wants macos; then
    if (( KIT_BUILD )); then
        kit_step "Building for macOS"
        make deps
        xcodebuild -project HiDeF.xcodeproj -scheme HiDeF -configuration Debug -destination platform=macOS \
            -derivedDataPath $DERIVED CODE_SIGNING_ALLOWED=NO -quiet build
    fi
    # A locked Mac has loginwindow in front, and no window can come forward.
    front=$(lsappinfo info -only pid "$(lsappinfo front)" | tr -dc 0-9)
    [[ -n $front && $front == $(pgrep -x loginwindow | head -1 || true) ]] \
        && kit_fail "the Mac is locked: unlock it, then run again with --no-build macos"
    app=$(kit_mac_copy $DERIVED/Build/Products/Debug/HighDeF.app $BUNDLE_ID.screenshots)
    # The window takes its title from the file, so the Mac opens the demo under
    # the name iOS gives it.
    mkdir -p "$KIT_WORK/demo"
    cp Resources/Demo/demo.h5 "$KIT_WORK/demo/$DEMO"
    for look in $APPEARANCES; do
        for entry in $MAC_SHOTS; do
            IFS=: read -r name object view span <<< "$entry"
            kit_step "macOS $look ${name:-main}"
            kit_mac_shot "$app" "$(kit_name macOS "$name" $look)" --open "$KIT_WORK/demo/$DEMO" -- \
                "${(@f)$(shot_arguments "$object" "$view" "$span")}" \
                -ScreenshotWindow $MAC_WINDOW -ScreenshotAppearance $look
        done
    done
fi

kit_finish
