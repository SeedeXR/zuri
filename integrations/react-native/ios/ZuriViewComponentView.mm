// The Fabric component ZuriView (codegen's spec: src/ZuriViewNativeComponent.ts): its props, its
// event and its commands handed to ZuriRNView (Swift), which it shows.
#import <React/RCTViewComponentView.h>
#import <react/renderer/components/ZuriViewSpec/ComponentDescriptors.h>
#import <react/renderer/components/ZuriViewSpec/EventEmitters.h>
#import <react/renderer/components/ZuriViewSpec/Props.h>
#import <react/renderer/components/ZuriViewSpec/RCTComponentViewHelpers.h>

// (Where the app's pods are frameworks, the Swift header is the framework's.)
#if __has_include(<zuri_react_native/zuri_react_native-Swift.h>)
#import <zuri_react_native/zuri_react_native-Swift.h>
#else
#import "zuri_react_native-Swift.h"
#endif

using namespace facebook::react;

@interface ZuriViewComponentView : RCTViewComponentView <RCTZuriViewViewProtocol>
@end

@implementation ZuriViewComponentView {
  ZuriRNView *_view;
}

+ (ComponentDescriptorProvider)componentDescriptorProvider
{
  return concreteComponentDescriptorProvider<ZuriViewComponentDescriptor>();
}

- (instancetype)initWithFrame:(CGRect)frame
{
  if (self = [super initWithFrame:frame]) {
    static const auto defaultProps = std::make_shared<const ZuriViewProps>();
    _props = defaultProps;
    _view = [[ZuriRNView alloc] initWithFrame:frame];
    __weak ZuriViewComponentView *weakSelf = self;
    _view.onEvent = ^(NSString *name) {
      ZuriViewComponentView *strongSelf = weakSelf;
      if (strongSelf && strongSelf->_eventEmitter) {
        std::static_pointer_cast<const ZuriViewEventEmitter>(strongSelf->_eventEmitter)->onZuriEvent({.name = std::string(name.UTF8String)});
      }
    };
    self.contentView = _view;
  }
  return self;
}

- (void)updateProps:(Props::Shared const &)props oldProps:(Props::Shared const &)oldProps
{
  const auto &next = *std::static_pointer_cast<const ZuriViewProps>(props);
  [_view updateWithData:[NSString stringWithUTF8String:next.data.c_str()] artboard:next.artboard layout:next.layout];
  [super updateProps:props oldProps:oldProps];
}

// (Fabric keeps views to use again: one kept lets its scene go, so the next starts afresh.)
- (void)prepareForRecycle
{
  [_view updateWithData:@"" artboard:0 layout:0];
  [super prepareForRecycle];
}

- (void)handleCommand:(const NSString *)commandName args:(const NSArray *)args
{
  RCTZuriViewHandleCommand(self, commandName, args);
}

- (void)fire:(NSString *)name
{
  [_view fire:name];
}

- (void)setNumber:(NSString *)name value:(double)value
{
  [_view setNumber:name value:value];
}

- (void)setString:(NSString *)name value:(NSString *)value
{
  [_view setString:name value:value];
}

- (void)setColor:(NSString *)name argb:(NSInteger)argb
{
  [_view setColor:name argb:(int32_t)argb];
}

- (void)pointer:(NSInteger)kind x:(double)x y:(double)y
{
  [_view pointer:kind x:x y:y];
}

@end

Class<RCTComponentViewProtocol> ZuriViewCls(void)
{
  return ZuriViewComponentView.class;
}
