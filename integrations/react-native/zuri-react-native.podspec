# Zuri for React Native on iOS: the Fabric component (ios/) over the Swift package's sources,
# zuri.h and XCFramework, copied into vendor/apple by scripts/build-react-native.sh.
require 'json'
package = JSON.parse(File.read(File.join(__dir__, 'package.json')))

Pod::Spec.new do |s|
  s.name = 'zuri-react-native'
  s.version = package['version']
  s.summary = package['description']
  s.homepage = 'https://github.com/SeedeXR/zuri'
  s.license = package['license']
  s.author = 'SeedeXR'
  s.source = { :path => '.' }
  s.platforms = { :ios => '16.0' }
  s.source_files = 'ios/**/*.{h,m,mm,swift}', 'vendor/apple/*.{h,swift}'
  s.vendored_frameworks = 'vendor/apple/ZuriC.xcframework'
  s.swift_version = '5.9'
  install_modules_dependencies(s)
end
