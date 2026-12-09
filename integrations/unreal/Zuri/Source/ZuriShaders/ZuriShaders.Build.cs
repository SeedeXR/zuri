using UnrealBuildTool;

// The compositor's global shaders (Shaders/Private/ZuriCompositor.usf, generated from the runtime's
// WGSL): a module of their own, loaded before the engine compiles its global shaders.
public class ZuriShaders : ModuleRules
{
	public ZuriShaders(ReadOnlyTargetRules Target) : base(Target)
	{
		PublicDependencyModuleNames.AddRange(new string[] { "Core", "RenderCore", "RHI" });
		PrivateDependencyModuleNames.AddRange(new string[] { "Projects" });
	}
}
