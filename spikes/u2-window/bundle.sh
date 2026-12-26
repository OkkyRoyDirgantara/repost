#!/bin/zsh
# Ad hoc signed .app with hardened runtime, only for this spike.
here=${0:A:h}; app=$here/run/U2Window.app; rm -rf $app; mkdir -p $app/Contents/MacOS
cp $here/target/release/u2-window $app/Contents/MacOS/
cat > $app/Contents/Info.plist <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>test.u2.window</string>
<key>CFBundleName</key><string>U2Window</string>
<key>CFBundleExecutable</key><string>u2-window</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.0.1</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSSupportsAutomaticTermination</key><false/>
<key>NSSupportsSuddenTermination</key><false/>
</dict></plist>
P
codesign --force --options runtime -s - $app && codesign -dv $app 2>&1 | grep -E "Identifier|flags|Signature"
