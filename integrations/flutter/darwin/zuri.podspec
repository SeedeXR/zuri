# The plugin's iOS and macOS part: the runtime's XCFramework (copied here from integrations/apple:
# see the README), a static library linked into the app. dart:ffi looks its functions up by name
# (DynamicLibrary.process()), so the app's link keeps each one the Dart code names (`-u`), and a
# release build strips only non-global names.
dart = %w[lib/src/bindings.dart lib/zuri.dart].map { |f| File.read(File.join(File.dirname(__FILE__), '..', f)) }.join
kept = dart.scan(/'(zuri_[a-z_]+)'/).flatten.uniq.sort

Pod::Spec.new do |s|
  s.name = 'zuri'
  s.version = '0.1.0'
  s.summary = 'Zuri for Flutter: the runtime for iOS and macOS.'
  s.homepage = 'https://github.com/SeedeXR/zuri'
  s.license = { :type => 'MIT' }
  s.author = 'SeedeXR'
  s.source = { :path => '.' }
  s.vendored_frameworks = 'ZuriC.xcframework'
  # (Luau's C++ is in the runtime.)
  s.libraries = 'c++'
  s.user_target_xcconfig = {
    'OTHER_LDFLAGS' => '$(inherited) ' + kept.map { |name| "-Wl,-u,_#{name}" }.join(' '),
    'STRIP_STYLE' => 'non-global',
  }
  # (What the XCFramework is built for: scripts/build-apple.sh.)
  s.ios.deployment_target = '16.0'
  s.osx.deployment_target = '13.0'
  s.ios.dependency 'Flutter'
  s.osx.dependency 'FlutterMacOS'
end
