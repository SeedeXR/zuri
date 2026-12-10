# The plugin's iOS and macOS part: the runtime's XCFramework (copied here from integrations/apple:
# see the README) and the functions the package looks up, kept (Classes/zuri_keep.c).
Pod::Spec.new do |s|
  s.name = 'zuri'
  s.version = '0.1.0'
  s.summary = 'Zuri for Flutter: the runtime for iOS and macOS.'
  s.homepage = 'https://github.com/SeedeXR/zuri'
  s.license = { :type => 'MIT' }
  s.author = 'SeedeXR'
  s.source = { :path => '.' }
  s.source_files = 'Classes/**/*'
  s.vendored_frameworks = 'ZuriC.xcframework'
  # (Luau's C++ is in the runtime.)
  s.libraries = 'c++'
  # (What the XCFramework is built for: scripts/build-apple.sh.)
  s.ios.deployment_target = '16.0'
  s.osx.deployment_target = '13.0'
  s.ios.dependency 'Flutter'
  s.osx.dependency 'FlutterMacOS'
end
