#include "Components/StaticMeshComponent.h"
#include "AudioDeviceManager.h"
#include "Components/AudioComponent.h"
#include "Sound/SoundCue.h"
#include "UObject/UObjectIterator.h"
#include "DynamicRHI.h"
#include "Engine/Engine.h"
#include "Engine/StaticMesh.h"
#include "Engine/StaticMeshActor.h"
#include "Engine/Texture2D.h"
#include "Engine/TextureRenderTarget2D.h"
#include "Engine/World.h"
#include "Framework/Application/SlateApplication.h"
#include "Input/Events.h"
#include "Input/HittestGrid.h"
#include "InputCoreTypes.h"
#include "Interfaces/IPluginManager.h"
#include "Kismet/KismetRenderingLibrary.h"
#include "Materials/Material.h"
#include "UObject/UObjectHash.h"
#include "Materials/MaterialExpressionTextureSampleParameter2D.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Misc/AutomationTest.h"
#include "Misc/FileHelper.h"
#include "HAL/FileManager.h"
#include "Misc/PackageName.h"
#include "Misc/Paths.h"
#include "Misc/ScopeExit.h"
#include "PackageTools.h"
#include "RHICommandList.h"
#include "RenderDeferredCleanup.h"
#include "RenderingThread.h"
#include "SZuriWidget.h"
#include "ShaderCompiler.h"
#include "Sound/SoundWave.h"
#include "Slate/WidgetRenderer.h"
#include "Tests/AutomationCommon.h"
#include "TextureResource.h"
#include "Types/SlateConstants.h"
#include "UObject/Package.h"
#include "UObject/SavePackage.h"
#include "UObject/StrongObjectPtr.h"
#include "Widgets/Layout/SBox.h"
#include "Widgets/SVirtualWindow.h"
#include "Engine/TextureRenderTarget2D.h"
#include "ZuriComponent.h"
#include "ZuriCompositor.h"
#include "ZuriFile.h"
#include "ZuriFileFactory.h"
#include "ZuriInstance.h"
#include "ZuriTestEventSink.h"
#include "ZuriWidget.h"

#if WITH_DEV_AUTOMATION_TESTS

/** Imports a scene from the plugin's Resources folder, as dropping it on the Content Browser does; null, with the test failed, if it cannot. */
static UZuriFile* ImportScene(FAutomationTestBase& Test, const TCHAR* Filename, UObject* Parent = GetTransientPackage(), FName Name = NAME_None, EObjectFlags Flags = RF_Transient)
{
	const FString Path = FPaths::Combine(IPluginManager::Get().FindPlugin(TEXT("Zuri"))->GetBaseDir(), TEXT("Resources"), Filename);
	bool bCanceled = false;
	UZuriFile* File = Cast<UZuriFile>(NewObject<UZuriFileFactory>()->ImportObject(UZuriFile::StaticClass(), Parent, Name, Flags, Path, nullptr, bCanceled));
	Test.TestNotNull(FString::Printf(TEXT("%s imports"), Filename), File);
	return File;
}

/** A pixel of the instance's last Render. */
static FColor PixelAt(const UZuriInstance& Instance, int32 X, int32 Y)
{
	const uint8* Pixel = &Instance.GetPixels()[(Y * Instance.GetRenderSize().X + X) * 4];
	return FColor(Pixel[0], Pixel[1], Pixel[2], Pixel[3]);
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriButtonTest, "Zuri.Button", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/** Drives the button example the way UZuriWidget does: import, draw, settle, bind data, click. */
bool FZuriButtonTest::RunTest(const FString& Parameters)
{
	UZuriFile* File = ImportScene(*this, TEXT("button.zur"));
	if (!File)
	{
		return false;
	}
	TestTrue(TEXT("artboards"), File->ArtboardNames == TArray<FString>{ TEXT("Button") });

	AddExpectedErrorPlain(TEXT("not a .zur file"), EAutomationExpectedErrorFlags::Contains, 1);
	TestFalse(TEXT("bytes that are not a .zur are rejected"), File->SetData({ 'n', 'o', 'p', 'e' }));
	TestTrue(TEXT("a rejected load keeps the old contents"), File->ArtboardNames.Num() == 1 && File->GetHandle() != nullptr);

	AddExpectedErrorPlain(TEXT("no artboard called 'Missing'"), EAutomationExpectedErrorFlags::Contains, 1);
	TestNull(TEXT("an unknown artboard is refused"), UZuriInstance::Create(GetTransientPackage(), File, TEXT("Missing")));

	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), File, TEXT("Button"));
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	TestTrue(TEXT("artboard size"), Instance->GetArtboardSize() == FVector2D(320.0, 160.0));
	TestEqual(TEXT("state machines"), Instance->GetStateMachineNames().Num(), 1);
	TestEqual(TEXT("properties"), Instance->GetProperties().Num(), 5);
	TestTrue(TEXT("a property is found by name, and one that is not there is not"), Instance->HasProperty(TEXT("accent")) && !Instance->HasProperty(TEXT("nobody/accent")));
	TestTrue(TEXT("declared events"), Instance->GetDeclaredEvents() == TArray<FString>{ TEXT("clicked") });

	// A new instance plays its state machine: every layer is in a state and there is no timeline to seek.
	const TArray<int32> LayerStates = Instance->GetLayerStates();
	TestTrue(TEXT("every layer is in a state"), LayerStates.Num() > 0 && LayerStates[0] != INDEX_NONE);
	TestFalse(TEXT("a state machine cannot be sought"), Instance->Seek(1.0f));

	// Object ids are file indices; schema property key 3 is "x".
	uint32 Shape = 0;
	float X = 0.0f;
	while (Shape < 1000 && !Instance->GetObjectProperty(Shape, 3, X))
	{
		++Shape;
	}
	FColor NotAColor;
	TestTrue(TEXT("an object's x reads back, and is not a color"), X == 160.0f && !Instance->GetObjectPropertyColor(Shape, 3, NotAColor));

	UZuriTestEventSink* Sink = NewObject<UZuriTestEventSink>();
	Instance->OnZuriEvent.AddDynamic(Sink, &UZuriTestEventSink::HandleZuriEvent);

	// First frame.
	Instance->Advance(0.0f);
	TestTrue(TEXT("the first frame is drawn"), Instance->Render(320, 160));
	TestEqual(TEXT("button fill"), PixelAt(*Instance, 100, 80), FColor(0x4f, 0x7c, 0xff, 0xff));
	if (TestNotNull(TEXT("texture"), Instance->GetTexture()))
	{
		TestEqual(TEXT("texture width"), Instance->GetTexture()->GetSizeX(), 320);
		TestEqual(TEXT("texture height"), Instance->GetTexture()->GetSizeY(), 160);
		TestTrue(TEXT("texture format"), Instance->GetTexture()->GetPixelFormat() == PF_R8G8B8A8);
	}

	// An idle state machine settles, after which draws are skipped.
	for (int32 Frame = 0; Frame < 30; ++Frame)
	{
		Instance->Advance(1.0f / 60.0f);
		Instance->Render(320, 160);
	}
	TestFalse(TEXT("an idle instance reports no change"), Instance->Advance(1.0f / 60.0f));
	TestFalse(TEXT("an unchanged frame is not redrawn"), Instance->Render(320, 160));
	TestTrue(TEXT("a new size is redrawn"), Instance->Render(640, 320));
	TestEqual(TEXT("button fill at 2x"), PixelAt(*Instance, 200, 160), FColor(0x4f, 0x7c, 0xff, 0xff));

	// Data binding.
	const UTexture2D* Texture = Instance->GetTexture();
	TestTrue(TEXT("accent is set"), Instance->SetColor(TEXT("accent"), FColor(0xff, 0x33, 0x66)));
	TestEqual(TEXT("accent reads back"), Instance->GetColor(TEXT("accent")).ToFColorSRGB(), FColor(0xff, 0x33, 0x66));
	TestTrue(TEXT("a changed property reports a change"), Instance->Advance(0.0f));
	TestTrue(TEXT("a changed property is redrawn"), Instance->Render(640, 320));
	TestEqual(TEXT("recolored fill"), PixelAt(*Instance, 200, 160), FColor(0xff, 0x33, 0x66, 0xff));
	TestTrue(TEXT("the same size keeps its texture"), Instance->GetTexture() == Texture);
	AddExpectedErrorPlain(TEXT("no color property called 'missing'"), EAutomationExpectedErrorFlags::Contains, 1);
	TestFalse(TEXT("an unknown property is refused"), Instance->SetColor(TEXT("missing"), FColor::Black));

	// Pointer in, events out.
	Instance->PointerMove(FVector2D(320.0, 160.0));
	Instance->PointerDown(FVector2D(320.0, 160.0));
	Instance->PointerUp(FVector2D(320.0, 160.0));
	TestEqual(TEXT("clicks"), Instance->GetNumber(TEXT("clicks")), 1.0f);
	Instance->Advance(1.0f / 60.0f);
	TestTrue(TEXT("events"), Sink->Events == TArray<FName>{ FName(TEXT("clicked")) });

	// Fit and alignment: the artboard at its own size in the bottom-right corner of a surface twice as large.
	Instance->SetFit(EZuriFit::None);
	Instance->SetAlignment(EZuriAlignment::BottomRight);
	TestTrue(TEXT("a new fit and alignment are redrawn"), Instance->Render(640, 320));
	TestEqual(TEXT("nothing is drawn in the top-left quadrant"), int32(PixelAt(*Instance, 100, 80).A), 0);
	TestEqual(TEXT("the artboard sits in the bottom-right quadrant"), int32(PixelAt(*Instance, 320 + 100, 160 + 80).A), 255);

	// Reimport from the file the asset remembers.
	UZuriFileFactory* Factory = NewObject<UZuriFileFactory>();
	TArray<FString> SourceFiles;
	TestTrue(TEXT("the asset knows its source file"), Factory->CanReimport(File, SourceFiles) && SourceFiles.Num() == 1);
	TestTrue(TEXT("the asset reimports"), Factory->Reimport(File) == EReimportResult::Succeeded);
	TestTrue(TEXT("artboards after reimport"), File->ArtboardNames == TArray<FString>{ TEXT("Button") });

	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriImageTest, "Zuri.Image", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/** An embedded PNG is decoded by Unreal and reaches the runtime with its channels in the right order. */
bool FZuriImageTest::RunTest(const FString& Parameters)
{
	UZuriFile* File = ImportScene(*this, TEXT("image.zur"));
	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), File);
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}

	Instance->Advance(0.0f);
	TestTrue(TEXT("the first frame is drawn"), Instance->Render(64, 64));
	TestEqual(TEXT("swatch color"), PixelAt(*Instance, 32, 32), FColor(200, 100, 50, 255));
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriEnumTest, "Zuri.Enum", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/** An enum property lists its options, and is set and read by an option's name or by its position. */
bool FZuriEnumTest::RunTest(const FString& Parameters)
{
	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), ImportScene(*this, TEXT("enum.zur")));
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}

	const TArray<FZuriProperty> Properties = Instance->GetProperties();
	if (TestEqual(TEXT("properties"), Properties.Num(), 2))
	{
		TestTrue(TEXT("mode is an enum"), Properties[0].Name == TEXT("mode") && Properties[0].Type == EZuriPropertyType::Enum);
		TestTrue(TEXT("with its options in order"), Properties[0].Options == TArray<FString>{ TEXT("idle"), TEXT("busy"), TEXT("done") });
		TestTrue(TEXT("a number has no options"), Properties[1].Type == EZuriPropertyType::Number && Properties[1].Options.IsEmpty());
	}

	// The artboard nested in it as "card" has a string and an enum of its own, listed by its path.
	const TArray<FZuriProperty> Card = Instance->GetPropertiesIn(TEXT("card"));
	if (TestEqual(TEXT("properties of the nested artboard"), Card.Num(), 2))
	{
		TestTrue(TEXT("title is a string"), Card[0].Name == TEXT("title") && Card[0].Type == EZuriPropertyType::String && Card[0].Options.IsEmpty());
		TestTrue(TEXT("size is an enum with its options"), Card[1].Name == TEXT("size") && Card[1].Type == EZuriPropertyType::Enum && Card[1].Options == TArray<FString>{ TEXT("small"), TEXT("large") });
	}
	TestTrue(TEXT("a path that names no artboard lists nothing"), Instance->GetPropertiesIn(TEXT("nobody")).IsEmpty() && Instance->GetPropertiesIn(TEXT("card/title")).IsEmpty());

	// The same artboard nested as "rows" is a list with no copy: what each copy has is listed all the same,
	// with its type and options, and a copy that is not there lists nothing.
	const TArray<FZuriProperty> Rows = Instance->GetPropertiesIn(TEXT("rows"));
	TestTrue(TEXT("an empty list's rows are listed with their types"), Rows.Num() == 2 && Rows[0].Type == EZuriPropertyType::String && Rows[1].Type == EZuriPropertyType::Enum && Rows[1].Options.Num() == 2);
	TestTrue(TEXT("and there is none of them to read"), Instance->GetPropertiesIn(TEXT("rows/0")).IsEmpty() && !Instance->HasProperty(TEXT("rows/title")));
	// "fed" is a Row whose number the artboard writes (its place in the list): not the host's to set there.
	AddExpectedErrorPlain(TEXT("no number property called 'fed/at' for the host to set"), EAutomationExpectedErrorFlags::Contains, 1);
	TestFalse(TEXT("a property bound from outside refuses the host"), Instance->SetNumber(TEXT("fed/at"), 3.0f));
	TestEqual(TEXT("and stays what the artboard wrote"), Instance->GetNumber(TEXT("fed/at")), 0.0f);
	// An event comes with the path of the nested artboard that reported it, while it is being broadcast.
	UZuriTestEventSink* Sink = NewObject<UZuriTestEventSink>();
	Sink->From = Instance;
	Instance->OnZuriEvent.AddDynamic(Sink, &UZuriTestEventSink::HandleZuriEvent);
	Instance->FireTrigger(TEXT("fed/go"));
	Instance->FireTrigger(TEXT("also/go"));
	Instance->Advance(0.0f);
	Instance->Advance(0.0f);
	TestTrue(TEXT("each event says where it came from"), Sink->Events.Num() == 2 && Sink->Sources == TArray<FString>{ TEXT("fed/0"), TEXT("also/0") } && Instance->GetEventSource().IsEmpty());

	// The file starts it on its second option.
	TestEqualSensitive(TEXT("the authored option, by name"), Instance->GetString(TEXT("mode")), FString(TEXT("busy")));
	TestEqual(TEXT("the authored option, by position"), Instance->GetNumber(TEXT("mode")), 1.0f);

	TestTrue(TEXT("set by name"), Instance->SetString(TEXT("mode"), TEXT("done")));
	TestEqual(TEXT("a name reads back as a position"), Instance->GetNumber(TEXT("mode")), 2.0f);
	TestEqualSensitive(TEXT("and as a name"), Instance->GetString(TEXT("mode")), FString(TEXT("done")));

	TestTrue(TEXT("set by position"), Instance->SetNumber(TEXT("mode"), 0.0f));
	TestEqualSensitive(TEXT("a position reads back as a name"), Instance->GetString(TEXT("mode")), FString(TEXT("idle")));
	TestEqual(TEXT("and as a position"), Instance->GetNumber(TEXT("mode")), 0.0f);

	AddExpectedErrorPlain(TEXT("with an option 'paused'"), EAutomationExpectedErrorFlags::Contains, 1);
	TestFalse(TEXT("a name that is not an option is refused"), Instance->SetString(TEXT("mode"), TEXT("paused")));
	TestEqualSensitive(TEXT("and the value stays"), Instance->GetString(TEXT("mode")), FString(TEXT("idle")));
	return true;
}

static FKeyEvent KeyEvent(const FKey& Key, bool bRepeat = false)
{
	return FKeyEvent(Key, FModifierKeysState(), 0u, bRepeat, 0u, 0u);
}

static FCharacterEvent CharacterEvent(TCHAR Character, bool bRepeat = false)
{
	return FCharacterEvent(Character, FModifierKeysState(), 0u, bRepeat);
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriSoundFormatsTest, "Zuri.SoundFormats", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/**
 * The importer's converter makes a Sound Wave of an MP3 and of an Ogg Vorbis as well (the Unity tests'
 * sounds.json: the click at 22,050 Hz, mono and stereo), as Rive's files carry their sounds.
 */
bool FZuriSoundFormatsTest::RunTest(const FString& Parameters)
{
	UZuriFile* File = ImportScene(*this, TEXT("sounds.zur"));
	if (!File || !TestEqual(TEXT("a Sound Wave for each of the two sounds"), File->Sounds.Num(), 2))
	{
		return false;
	}
	TArray<int32> Channels;
	for (const TPair<uint32, TObjectPtr<USoundWave>>& Sound : File->Sounds)
	{
		Channels.Add(Sound.Value->NumChannels);
		TestEqual(TEXT("sample rate"), Sound.Value->GetImportedSampleRate(), 22050u);
		TestTrue(TEXT("about as long as the click"), Sound.Value->GetDuration() > 0.04f && Sound.Value->GetDuration() < 0.2f);
	}
	Channels.Sort();
	TestEqual(TEXT("mono and stereo"), Channels, TArray<int32>({1, 2}));
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriSoundTest, "Zuri.Sound", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/**
 * Importing makes a Sound Wave of the file's sound, Advance reports it with its event, the asset keeps it when
 * saved and loaded again, and in a playing world the audio device starts it unless the instance is muted.
 * Without an audio device (-nosound) the last part is left out.
 */
bool FZuriSoundTest::RunTest(const FString& Parameters)
{
	UZuriFile* File = ImportScene(*this, TEXT("sound.zur"));
	if (!File || !TestEqual(TEXT("one Sound Wave for the file's one sound"), File->Sounds.Num(), 1))
	{
		return false;
	}
	USoundWave* Wave = File->Sounds.CreateConstIterator()->Value;
	// examples/assets/click.wav: 1,323 samples, 16-bit mono at 22,050 Hz.
	TestTrue(TEXT("the wave is kept inside the asset"), Wave->GetOuter() == File);
	TestEqual(TEXT("channels"), Wave->NumChannels, 1);
	TestEqual(TEXT("sample rate"), Wave->GetImportedSampleRate(), 22050u);
	TestEqual(TEXT("duration"), Wave->GetDuration(), 1323.0f / 22050.0f, 1e-4f);

	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), File);
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	UZuriTestEventSink* Sink = NewObject<UZuriTestEventSink>();
	Instance->OnZuriEvent.AddDynamic(Sink, &UZuriTestEventSink::HandleZuriEvent);
	Instance->OnZuriSound.AddDynamic(Sink, &UZuriTestEventSink::HandleZuriSound);
	Instance->Advance(0.0f);
	TestTrue(TEXT("no sound before the event"), Sink->Sounds.IsEmpty());

	TestTrue(TEXT("tap"), Instance->FireTrigger(TEXT("tap")));
	Instance->Advance(0.016f);
	TestTrue(TEXT("the event is reported"), Sink->Events == TArray<FName>{ TEXT("tapped") });
	TestTrue(TEXT("with its sound and volume"), Sink->Sounds.Num() == 1 && Sink->Sounds[0].Key == Wave && FMath::IsNearlyEqual(Sink->Sounds[0].Value, 0.8f));
	Instance->Advance(0.016f);
	TestEqual(TEXT("once"), Sink->Sounds.Num(), 1);

	// A reimport makes the wave again, under another name: the old one may be playing.
	TestEqual(TEXT("reimport"), NewObject<UZuriFileFactory>()->Reimport(File), EReimportResult::Succeeded);
	USoundWave* Again = File->Sounds.Num() == 1 ? File->Sounds.CreateConstIterator()->Value.Get() : nullptr;
	TestTrue(TEXT("a reimport makes the sound again"), Again && Again != Wave && Again->GetOuter() == File && Again->GetImportedSampleRate() == 22050u);
	// The instance made before it goes on with the version it plays: the pad comes to rest (its pulse lasts 0.3 s) and is tapped again.
	Instance->Advance(1.0f);
	Instance->Advance(1.0f);
	Instance->FireTrigger(TEXT("tap"));
	Instance->Advance(0.016f);
	TestTrue(TEXT("an instance from before the reimport keeps its sound"), Sink->Sounds.Num() == 2 && Sink->Sounds[1].Key == Wave);

	// A file filled with SetData has no Sound Waves: an instance of it says so once, and reports events without sounds.
	TArray<uint8> Bytes;
	FFileHelper::LoadFileToArray(Bytes, *FPaths::Combine(IPluginManager::Get().FindPlugin(TEXT("Zuri"))->GetBaseDir(), TEXT("Resources"), TEXT("sound.zur")));
	UZuriFile* Bare = NewObject<UZuriFile>();
	AddExpectedMessagePlain(TEXT("has sounds but no Sound Waves"), ELogVerbosity::Warning, EAutomationExpectedMessageFlags::Contains, 1);
	UZuriInstance* Silent = Bare->SetData(MoveTemp(Bytes)) ? UZuriInstance::Create(GetTransientPackage(), Bare) : nullptr;
	if (!TestNotNull(TEXT("an instance of a file that was not imported"), Silent))
	{
		return false;
	}
	Silent->OnZuriEvent.AddDynamic(Sink, &UZuriTestEventSink::HandleZuriEvent);
	Silent->OnZuriSound.AddDynamic(Sink, &UZuriTestEventSink::HandleZuriSound);
	Silent->Advance(0.0f);
	Silent->FireTrigger(TEXT("tap"));
	Silent->Advance(0.016f);
	TestTrue(TEXT("its event is reported without a sound"), Sink->Events.Num() == 3 && Sink->Sounds.Num() == 2);

	AddExpectedErrorPlain(TEXT("not a .zur file"), EAutomationExpectedErrorFlags::Contains, 1);
	TestFalse(TEXT("rejected bytes"), File->SetData({ 'n', 'o', 'p', 'e' }));
	TestEqual(TEXT("a rejected load keeps the sounds"), File->Sounds.Num(), 1);

	// Saved and loaded again, as after a restart of the editor. /Temp/ is the project's Saved folder.
	const TCHAR* PackageName = TEXT("/Temp/ZuriSoundTest");
	const FString PackageFile = FPackageName::LongPackageNameToFilename(PackageName, FPackageName::GetAssetPackageExtension());
	ON_SCOPE_EXIT
	{
		if (UPackage* Mounted = FindPackage(nullptr, PackageName))
		{
			ResetLoaders(Mounted);
		}
		IFileManager::Get().Delete(*PackageFile);
	};
	UPackage* Package = CreatePackage(PackageName);
	UZuriFile* Kept = ImportScene(*this, TEXT("sound.zur"), Package, TEXT("ZuriSoundTest"), RF_Public | RF_Standalone);
	FSavePackageArgs SaveArgs;
	SaveArgs.TopLevelFlags = RF_Public | RF_Standalone;
	if (!Kept || !TestTrue(TEXT("the asset is saved"), UPackage::SavePackage(Package, Kept, *PackageFile, SaveArgs)))
	{
		return false;
	}
	// Unloading collects garbage: nothing made above this line is used below it.
	TestTrue(TEXT("and unloaded"), UPackageTools::UnloadPackages({ Package }) && !FindPackage(nullptr, PackageName));
	UZuriFile* Loaded = LoadObject<UZuriFile>(nullptr, TEXT("/Temp/ZuriSoundTest.ZuriSoundTest"));
	USoundWave* Reloaded = Loaded && Loaded->Sounds.Num() == 1 ? Loaded->Sounds.CreateConstIterator()->Value.Get() : nullptr;
	if (!TestTrue(TEXT("loaded again it has its sound"), Reloaded && Reloaded->GetOuter() == Loaded && Reloaded->NumChannels == 1 && FMath::IsNearlyEqual(Reloaded->GetDuration(), 1323.0f / 22050.0f, 1e-4f)))
	{
		return false;
	}

	FTestWorldWrapper WorldWrapper;
	if (!WorldWrapper.CreateTestWorld(EWorldType::Game) || !WorldWrapper.BeginPlayInTestWorld())
	{
		WorldWrapper.ForwardErrorMessages(this);
		return false;
	}
	UWorld* World = WorldWrapper.GetTestWorld();
	FAudioDeviceManager* Devices = GEngine->GetAudioDeviceManager();
	if (!Devices || !World->GetAudioDevice())
	{
		return true;
	}
	UZuriComponent* Component = NewObject<UZuriComponent>(World->SpawnActor<AActor>());
	Component->File = Loaded;
	Component->bMuted = true;
	// The actor is playing, so registering the component begins its play.
	Component->RegisterComponent();
	if (!TestNotNull(TEXT("play begins with an instance"), Component->GetInstance()))
	{
		return false;
	}
	TStrongObjectPtr<UZuriTestEventSink> Reports(NewObject<UZuriTestEventSink>());
	Component->GetInstance()->OnZuriSound.AddDynamic(Reports.Get(), &UZuriTestEventSink::HandleZuriSound);
	// Taps, then whether the audio device starts the wave: within 2 s of the world's time, and at least 0.4 s of the clock's.
	// The pad is at rest again by then (its pulse lasts 0.3 s), so the next tap counts.
	const auto Heard = [&]()
	{
		Component->GetInstance()->FireTrigger(TEXT("tap"));
		bool bHeard = false;
		for (int32 Tick = 0; Tick < 200 && !bHeard; ++Tick)
		{
			WorldWrapper.TickTestWorld();
			Devices->UpdateActiveAudioDevices(true);
			FPlatformProcess::Sleep(0.002f);
			bHeard = Reloaded->IsGeneratingAudio();
		}
		return bHeard;
	};
	TestFalse(TEXT("a muted instance plays nothing"), Heard());
	TestTrue(TEXT("and still reports the sound"), Reports->Sounds.Num() == 1 && Reports->Sounds[0].Key == Reloaded);
	Component->GetInstance()->bMuted = false;
	TestTrue(TEXT("the audio device starts the sound"), Heard());

	// hum.zur: `hum` reports an event that plays its sound over and over (at 1.5 times its speed); `hush` one that
	// stops it. Still playing well after the sound's own length, then stopped.
	UZuriComponent* Humming = NewObject<UZuriComponent>(World->SpawnActor<AActor>());
	Humming->File = ImportScene(*this, TEXT("hum.zur"));
	Humming->RegisterComponent();
	USoundWave* Hum = Humming->File && Humming->File->Sounds.Num() == 1 ? Humming->File->Sounds.CreateConstIterator()->Value.Get() : nullptr;
	if (!TestNotNull(TEXT("hum's instance"), Humming->GetInstance()) || !TestNotNull(TEXT("hum's wave"), Hum))
	{
		return false;
	}
	const auto Run = [&](float Seconds)
	{
		for (const double Until = FPlatformTime::Seconds() + Seconds; FPlatformTime::Seconds() < Until;)
		{
			WorldWrapper.TickTestWorld();
			Devices->UpdateActiveAudioDevices(true);
			FPlatformProcess::Sleep(0.002f);
		}
	};
	Humming->GetInstance()->FireTrigger(TEXT("hum"));
	Run(0.3f);
	// (Seamlessly, as the engine loops a wave: what plays it ends no time round to be started again, which leaves a gap.)
	int32 Rounds = 0;
	TArray<TPair<TWeakObjectPtr<UAudioComponent>, FDelegateHandle>> Watched;
	USoundCue* Cued = nullptr;
	for (TObjectIterator<UAudioComponent> It; It; ++It)
	{
		// (What plays hum: its wave, or a cue of it; not what is still playing the other test's click.)
		if (It->GetWorld() == World && It->IsPlaying() && (It->Sound == Hum || Cast<USoundCue>(It->Sound)))
		{
			Watched.Emplace(*It, It->OnAudioFinishedNative.AddLambda([&Rounds](UAudioComponent*) { ++Rounds; }));
			Cued = Cast<USoundCue>(It->Sound);
		}
	}
	// (At the wave's own volume and pitch: a new cue's are three quarters and one.)
	TestTrue(TEXT("the loop at its wave's volume"), Cued && Cued->VolumeMultiplier == 1.0f && Cued->PitchMultiplier == 1.0f);
	Run(1.0f);
	for (const auto& [Weak, Handle] : Watched)
	{
		if (UAudioComponent* Playing = Weak.Get())
		{
			Playing->OnAudioFinishedNative.Remove(Handle);
		}
	}
	TestTrue(TEXT("a sound over and over plays on past its length, with no time round ended and started again"),
		Watched.Num() == 1 && Rounds == 0 && Hum->IsGeneratingAudio());
	Humming->GetInstance()->bMuted = true;
	Run(0.5f);
	TestFalse(TEXT("muted, it stops"), Hum->IsGeneratingAudio());
	Humming->GetInstance()->bMuted = false;
	Run(0.5f);
	TestTrue(TEXT("unmuted, it plays again"), Hum->IsGeneratingAudio());
	// Stopped while muted, it stays stopped.
	Humming->GetInstance()->bMuted = true;
	Run(0.3f);
	Humming->GetInstance()->FireTrigger(TEXT("hush"));
	Run(0.3f);
	Humming->GetInstance()->bMuted = false;
	Run(0.5f);
	TestFalse(TEXT("stopped while muted, it stays stopped"), Hum->IsGeneratingAudio());
	Humming->GetInstance()->FireTrigger(TEXT("hum"));
	Run(0.5f);
	TestTrue(TEXT("and starts again on its event"), Hum->IsGeneratingAudio());
	Humming->GetInstance()->FireTrigger(TEXT("hush"));
	Run(0.5f);
	TestFalse(TEXT("an event that stops it stops it"), Hum->IsGeneratingAudio());
	AddInfo(TEXT("Zuri sound test played on the audio device"));
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriSaveForCookTest, "Zuri.SaveForCook", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/**
 * sound.zur and shader.zur imported and saved in the project's content as /Game/ZuriCook/Sound and
 * /Game/ZuriCook/Shader (its sound, its material), for scripts/verify-engines.sh to cook; only with
 * -ZuriCook on the command line (which that passes), so as to write nothing into another project.
 */
bool FZuriSaveForCookTest::RunTest(const FString& Parameters)
{
	if (!FParse::Param(FCommandLine::Get(), TEXT("ZuriCook")))
	{
		AddInfo(TEXT("left out: no -ZuriCook"));
		return true;
	}
	const auto Save = [this](const TCHAR* Scene, const TCHAR* Name, const TCHAR* Asset) -> UZuriFile*
	{
		UPackage* Package = CreatePackage(Name);
		UZuriFile* File = ImportScene(*this, Scene, Package, Asset, RF_Public | RF_Standalone);
		FSavePackageArgs Args;
		Args.TopLevelFlags = RF_Public | RF_Standalone;
		const FString Path = FPackageName::LongPackageNameToFilename(Name, FPackageName::GetAssetPackageExtension());
		return File && TestTrue(FString::Printf(TEXT("%s saved"), Name), UPackage::SavePackage(Package, File, *Path, Args)) ? File : nullptr;
	};
	UZuriFile* Sound = Save(TEXT("sound.zur"), TEXT("/Game/ZuriCook/Sound"), TEXT("Sound"));
	UZuriFile* Shader = Save(TEXT("shader.zur"), TEXT("/Game/ZuriCook/Shader"), TEXT("Shader"));
	return TestTrue(TEXT("its sound"), Sound && Sound->Sounds.Num() == 1) && TestTrue(TEXT("its material"), Shader && Shader->ShaderMaterials.Num() == 1);
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriScrollTest, "Zuri.Scroll", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/** A Layout that scrolls goes with a press once the press has gone further than the drag threshold. */
bool FZuriScrollTest::RunTest(const FString& Parameters)
{
	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), ImportScene(*this, TEXT("scroll.zur")));
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	Instance->Advance(0.0f);
	// Nothing is rendered: a pixel is a unit of the artboard. A press that goes 6 pixels up.
	const auto Drag = [Instance]()
	{
		Instance->PointerDown(FVector2D(40.0, 40.0));
		Instance->PointerMove(FVector2D(40.0, 34.0));
		Instance->Advance(0.0f);
		Instance->PointerUp(FVector2D(40.0, 34.0));
		Instance->Advance(0.0f);
		return Instance->GetNumber(TEXT("scrolled"));
	};
	TestEqual(TEXT("a press that goes 6 pixels is a tap while the threshold is 8"), Drag(), 0.0f);
	Instance->SetDragThreshold(2.0f);
	TestEqual(TEXT("with a threshold of 2 it scrolls by the 4 beyond"), Drag(), 4.0f);

	// Through a widget, at a layout scale of 2: the threshold is Slate's drag trigger distance, which is in pixels
	// of the screen whatever the scale, and the runtime follows the pointer that pressed. Nothing is drawn, so a
	// pixel is still a unit of the artboard.
	UZuriWidget* Widget = NewObject<UZuriWidget>();
	Widget->File = ImportScene(*this, TEXT("scroll.zur"));
	const TSharedRef<SWidget> SlateWidget = Widget->TakeWidget();
	UZuriInstance* Shown = Widget->GetInstance();
	if (!TestNotNull(TEXT("the widget's instance"), Shown))
	{
		return false;
	}
	Shown->Advance(0.0f);
	const FGeometry Geometry = FGeometry::MakeRoot(FVector2D(40.0, 60.0), FSlateLayoutTransform(2.0f));
	const float Threshold = FSlateApplication::Get().GetDragTriggerDistance();
	// Pointer `Index`, `Up` pixels above (40, 50).
	const auto Pointer = [](uint32 Index, float Up)
	{
		const FVector2f Position(40.0f, 50.0f - Up);
		return FPointerEvent(Index, Position, Position, TSet<FKey>{ EKeys::LeftMouseButton }, EKeys::LeftMouseButton, 0.0f, FModifierKeysState());
	};
	const auto Scrolled = [Shown]()
	{
		Shown->Advance(0.0f);
		return Shown->GetNumber(TEXT("scrolled"));
	};
	SlateWidget->OnMouseButtonDown(Geometry, Pointer(0, 0.0f));
	SlateWidget->OnMouseMove(Geometry, Pointer(0, Threshold - 1.0f));
	TestEqual(TEXT("a press within Slate's drag trigger distance is a tap"), Scrolled(), 0.0f);
	SlateWidget->OnMouseButtonUp(Geometry, Pointer(0, Threshold - 1.0f));

	SlateWidget->OnMouseButtonDown(Geometry, Pointer(0, 0.0f));
	SlateWidget->OnMouseButtonDown(Geometry, Pointer(1, 20.0f));
	SlateWidget->OnMouseMove(Geometry, Pointer(0, Threshold + 6.0f));
	TestEqual(TEXT("beyond it, a scroll; a second pointer pressing meanwhile is not the scene's"), Scrolled(), 6.0f);
	SlateWidget->OnMouseButtonUp(Geometry, Pointer(1, 20.0f));
	SlateWidget->OnMouseMove(Geometry, Pointer(0, Threshold + 10.0f));
	TestEqual(TEXT("nor is its release: the first goes on scrolling"), Scrolled(), 10.0f);
	SlateWidget->OnMouseButtonUp(Geometry, Pointer(0, Threshold + 10.0f));

	// The wheel, as a scroll box takes it: a notch down is Slate's scroll amount, in pixels at this layout scale
	// (the list has 150 to go in all). With Shift it is sideways, where this list does not go: not handled.
	const auto Wheel = [](float Delta, bool bShift)
	{
		const FVector2f Position(40.0f, 50.0f);
		return FPointerEvent(0, Position, Position, TSet<FKey>(), FKey(), Delta, FModifierKeysState(bShift, false, false, false, false, false, false, false, false));
	};
	TestTrue(TEXT("a notch of the wheel over the list is handled"), SlateWidget->OnMouseWheel(Geometry, Wheel(-1.0f, false)).IsEventHandled());
	const float Wheeled = FMath::Min(10.0f + 2.0f * GetGlobalScrollAmount(), 150.0f);
	TestEqual(TEXT("and scrolls it by Slate's scroll amount"), Scrolled(), Wheeled);
	TestFalse(TEXT("sideways there is nowhere to go: left to the widgets around"), SlateWidget->OnMouseWheel(Geometry, Wheel(-1.0f, true)).IsEventHandled());
	TestTrue(TEXT("and back"), SlateWidget->OnMouseWheel(Geometry, Wheel(1.0f, false)).IsEventHandled());
	TestEqual(TEXT("to where it was"), Scrolled(), 10.0f);

	// Slate takes the press away: for the scene the pointer has left, and a move after it scrolls nothing.
	SlateWidget->OnMouseButtonDown(Geometry, Pointer(0, 0.0f));
	SlateWidget->OnMouseCaptureLost(FCaptureLostEvent(0, 0));
	SlateWidget->OnMouseMove(Geometry, Pointer(0, Threshold + 20.0f));
	TestEqual(TEXT("a press that Slate took away is over"), Scrolled(), 10.0f);

	// The widget stops showing the instance in the middle of a press: the press is over, and another pointer's is the scene's.
	SlateWidget->OnMouseButtonDown(Geometry, Pointer(0, 0.0f));
	TestFalse(TEXT("while a press is open another pointer is not the scene's"), Shown->PointerDown(FVector2D(40.0, 50.0), 5));
	StaticCastSharedRef<SZuriWidget>(SlateWidget)->SetInstance(nullptr);
	TestTrue(TEXT("a press ends when its widget shows another instance"), Shown->PointerDown(FVector2D(40.0, 50.0), 5));
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriKeysTest, "Zuri.Keys", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/** Keys reach a scene's listeners: by name through the instance, and from Slate's key events through the widget. */
bool FZuriKeysTest::RunTest(const FString& Parameters)
{
	// The button: Enter clicks it.
	UZuriInstance* Button = UZuriInstance::Create(GetTransientPackage(), ImportScene(*this, TEXT("button.zur")));
	if (!TestNotNull(TEXT("button"), Button))
	{
		return false;
	}
	UZuriTestEventSink* Sink = NewObject<UZuriTestEventSink>();
	Button->OnZuriEvent.AddDynamic(Sink, &UZuriTestEventSink::HandleZuriEvent);
	for (int32 Frame = 0; Frame < 30; ++Frame)
	{
		Button->Advance(1.0f / 60.0f);
		Button->Render(320, 160);
	}
	TestFalse(TEXT("the button has settled"), Button->Advance(1.0f / 60.0f));

	TestTrue(TEXT("Enter going down is heard"), Button->Key(TEXT("Enter"), true));
	TestEqual(TEXT("clicks"), Button->GetNumber(TEXT("clicks")), 1.0f);
	TestTrue(TEXT("a key that was heard reports a change"), Button->Advance(1.0f / 60.0f));
	TestTrue(TEXT("and is redrawn"), Button->Render(320, 160));
	TestTrue(TEXT("events"), Sink->Events == TArray<FName>{ FName(TEXT("clicked")) });
	TestFalse(TEXT("a key no listener waits for is not heard"), Button->Key(TEXT("q"), true));
	TestFalse(TEXT("nor is Enter going up"), Button->Key(TEXT("Enter"), false));
	TestFalse(TEXT("nor a name in another case"), Button->Key(TEXT("enter"), true));
	TestEqual(TEXT("clicks stay"), Button->GetNumber(TEXT("clicks")), 1.0f);

	// The widget, with a scene that counts: "a" down and up by 1, space down and Escape up by 10.
	UZuriWidget* Widget = NewObject<UZuriWidget>();
	Widget->File = ImportScene(*this, TEXT("keys.zur"));
	const TSharedRef<SWidget> SlateWidget = Widget->TakeWidget();
	UZuriInstance* Instance = Widget->GetInstance();
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	TestFalse(TEXT("a widget does not take the keyboard focus unless asked"), SlateWidget->SupportsKeyboardFocus());
	const FGeometry Geometry;
	const auto Counts = [Instance]() { return FIntPoint(FMath::RoundToInt32(Instance->GetNumber(TEXT("downs"))), FMath::RoundToInt32(Instance->GetNumber(TEXT("ups")))); };

	// A key that types a character is sent when the character arrives, and goes up with the same character.
	TestFalse(TEXT("a letter's key event is not the scene's"), SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::A)).IsEventHandled());
	TestTrue(TEXT("its character is"), SlateWidget->OnKeyChar(Geometry, CharacterEvent(TEXT('a'))).IsEventHandled() && Counts() == FIntPoint(1, 0));
	TestTrue(TEXT("the key goes up as that character"), SlateWidget->OnKeyUp(Geometry, KeyEvent(EKeys::A)).IsEventHandled() && Counts() == FIntPoint(1, 1));
	TestFalse(TEXT("and only once"), SlateWidget->OnKeyUp(Geometry, KeyEvent(EKeys::A)).IsEventHandled());

	// With Shift the same key types another character, which this scene does not wait for.
	SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::A));
	TestFalse(TEXT("a capital is another key"), SlateWidget->OnKeyChar(Geometry, CharacterEvent(TEXT('A'))).IsEventHandled());
	TestFalse(TEXT("going up too"), SlateWidget->OnKeyUp(Geometry, KeyEvent(EKeys::A)).IsEventHandled());
	TestTrue(TEXT("nothing was counted for it"), Counts() == FIntPoint(1, 1));

	SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::SpaceBar));
	TestTrue(TEXT("space is the character it types"), SlateWidget->OnKeyChar(Geometry, CharacterEvent(TEXT(' '))).IsEventHandled() && Counts() == FIntPoint(11, 1));

	// A key with a name is sent from its key event; the control character that follows is not sent again.
	TestFalse(TEXT("Escape going down is not the scene's"), SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::Escape)).IsEventHandled());
	TestTrue(TEXT("Escape going up is"), SlateWidget->OnKeyUp(Geometry, KeyEvent(EKeys::Escape)).IsEventHandled() && Counts() == FIntPoint(11, 11));
	TestFalse(TEXT("Enter is left to Slate"), SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::Enter)).IsEventHandled());
	TestFalse(TEXT("and so is its control character"), SlateWidget->OnKeyChar(Geometry, CharacterEvent(TEXT('\r'))).IsEventHandled());
	TestTrue(TEXT("nothing else was counted"), Counts() == FIntPoint(11, 11));

	// A held key repeats. The scene hears the first press only, and the repeats stay the scene's.
	SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::A));
	SlateWidget->OnKeyChar(Geometry, CharacterEvent(TEXT('a')));
	SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::A, true));
	TestTrue(TEXT("a repeated character is the scene's and is not heard again"), SlateWidget->OnKeyChar(Geometry, CharacterEvent(TEXT('a'), true)).IsEventHandled() && Counts() == FIntPoint(12, 11));

	// Its key-up would go to whoever has the keyboard focus by then.
	SlateWidget->OnFocusLost(FFocusEvent());
	TestTrue(TEXT("a key that is down goes up when the focus is lost"), Counts() == FIntPoint(12, 12));
	TestFalse(TEXT("and not again when it is let go"), SlateWidget->OnKeyUp(Geometry, KeyEvent(EKeys::A)).IsEventHandled());
	TestFalse(TEXT("a repeat of a key that is not down here is left to Slate"), SlateWidget->OnKeyChar(Geometry, CharacterEvent(TEXT('a'), true)).IsEventHandled());
	TestTrue(TEXT("neither was counted"), Counts() == FIntPoint(12, 12));

	// "h" reports an event that asks for an address: the instance says which.
	UZuriTestEventSink* Asked = NewObject<UZuriTestEventSink>();
	Instance->OnZuriUrl.AddDynamic(Asked, &UZuriTestEventSink::HandleZuriUrl);
	TestTrue(TEXT("the key is heard"), Instance->Key(TEXT("h"), true));
	Instance->Advance(1.0f / 60.0f);
	TestTrue(TEXT("the address the event asks for"), Asked->Urls.Num() == 1 && Asked->Urls[0].Key == FName(TEXT("help")) && Asked->Urls[0].Value == TEXT("https://example.org/help"));

	// The same for a key with a name: Enter, held on a button.
	UZuriWidget* ButtonWidget = NewObject<UZuriWidget>();
	ButtonWidget->File = Button->GetFile();
	const TSharedRef<SWidget> ButtonSlate = ButtonWidget->TakeWidget();
	TestTrue(TEXT("Enter is the button's"), ButtonSlate->OnKeyDown(Geometry, KeyEvent(EKeys::Enter)).IsEventHandled());
	TestTrue(TEXT("a repeated Enter is the button's too"), ButtonSlate->OnKeyDown(Geometry, KeyEvent(EKeys::Enter, true)).IsEventHandled());
	TestEqual(TEXT("and is not another click"), ButtonWidget->GetInstance()->GetNumber(TEXT("clicks")), 1.0f);
	ButtonSlate->OnKeyUp(Geometry, KeyEvent(EKeys::Enter));
	TestFalse(TEXT("a repeat after the key went up is left to Slate"), ButtonSlate->OnKeyDown(Geometry, KeyEvent(EKeys::Enter, true)).IsEventHandled());
	return true;
}

// The tests below draw. They have the NonNullRHI flag, so an editor started with -nullrhi leaves them out.

/**
 * The pixels the GPU holds for a texture or a render target, in rows from the top.
 * Empty if there is no texture or the GPU has none for it, which PixelAt reads as transparent black.
 */
static TArray<FColor> ReadGpuPixels(UTexture* Texture)
{
	TArray<FColor> Pixels;
	FTextureResource* Resource = Texture ? Texture->GetResource() : nullptr;
	if (!Resource)
	{
		return Pixels;
	}
	ENQUEUE_RENDER_COMMAND(ZuriReadGpuPixels)([Resource, &Pixels](FRHICommandListImmediate& RHICmdList)
	{
		// The render thread makes TextureRHI, so it is only known here.
		if (Resource->TextureRHI)
		{
			RHICmdList.ReadSurfaceData(Resource->TextureRHI, FIntRect(0, 0, Resource->GetSizeX(), Resource->GetSizeY()), Pixels, FReadSurfaceDataFlags());
		}
	});
	FlushRenderingCommands();
	return Pixels;
}

/** A pixel of an image that is Width wide; transparent black if the image does not have it. */
static FColor PixelAt(const TArray<FColor>& Pixels, int32 Width, int32 X, int32 Y)
{
	const int32 Index = Y * Width + X;
	return Pixels.IsValidIndex(Index) ? Pixels[Index] : FColor(0, 0, 0, 0);
}

/** The instance's last Render as colors, to compare with what the GPU holds. */
static TArray<FColor> RenderedPixels(const UZuriInstance& Instance)
{
	const TConstArrayView<uint8> Bytes = Instance.GetPixels();
	TArray<FColor> Pixels;
	for (int32 Index = 0; Index + 3 < Bytes.Num(); Index += 4)
	{
		Pixels.Add(FColor(Bytes[Index], Bytes[Index + 1], Bytes[Index + 2], Bytes[Index + 3]));
	}
	return Pixels;
}

/**
 * Tests that a color which went through a shader has the expected red, green and blue. Slate and materials decode
 * sRGB exactly and encode it with a power curve or the other way round, which moves a channel by a few steps.
 */
static void TestNearColor(FAutomationTestBase& Test, const TCHAR* What, FColor Actual, FColor Expected)
{
	const int32 Difference = FMath::Max3(FMath::Abs(Actual.R - Expected.R), FMath::Abs(Actual.G - Expected.G), FMath::Abs(Actual.B - Expected.B));
	Test.TestTrue(FString::Printf(TEXT("%s: %s is close to %s"), What, *Actual.ToString(), *Expected.ToString()), Difference <= 4);
}

static const FColor ButtonBlue(0x4f, 0x7c, 0xff);
static const FColor ButtonPink(0xff, 0x33, 0x66);

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriGamepadTest, "Zuri.Gamepad", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/** gamepad.zur (examples/gamepad.json): the left stick across into x while pad has the focus. */
bool FZuriGamepadTest::RunTest(const FString& Parameters)
{
	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), ImportScene(*this, TEXT("gamepad.zur")));
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	Instance->Play();
	TestTrue(TEXT("focused"), Instance->Focus(TEXT("pad")));
	TestFalse(TEXT("a gamepad that never came"), Instance->GamepadUpdate(1, { true }, { 0 }, { 0.5f }));
	TArray<float> Buttons, Axes;
	Buttons.SetNumZeroed(17);
	Axes.SetNumZeroed(6);
	Instance->GamepadConnected(1, true, Buttons, Axes);
	TestTrue(TEXT("the stick"), Instance->GamepadUpdate(1, { true }, { 0 }, { -0.5f }));
	TestFalse(TEXT("a button none hears"), Instance->GamepadUpdate(1, { false }, { 3 }, { 1.0f }));
	Instance->Advance(0.0f);
	TestEqual(TEXT("x"), Instance->GetNumber(TEXT("x")), -0.5f);
	Instance->GamepadDisconnected(1);
	TestFalse(TEXT("gone"), Instance->GamepadUpdate(1, { true }, { 0 }, { 0.5f }));

	// The widget: a trigger is an axis (5) and a button (7) in one change, so `trigger`, set from the button when the axis
	// moves, has the button's value of the same press.
	UZuriWidget* Widget = NewObject<UZuriWidget>();
	Widget->File = ImportScene(*this, TEXT("gamepad.zur"));
	const TSharedRef<SWidget> SlateWidget = Widget->TakeWidget();
	UZuriInstance* Shown = Widget->GetInstance();
	if (!TestNotNull(TEXT("the widget's instance"), Shown))
	{
		return false;
	}
	TestTrue(TEXT("focused in the widget's"), Shown->Focus(TEXT("pad")));
	const FAnalogInputEvent Trigger(EKeys::Gamepad_RightTriggerAxis, FModifierKeysState(), 0u, false, 0u, 0u, 0.8f);
	TestTrue(TEXT("the trigger is heard"), SlateWidget->OnAnalogValueChanged(FGeometry(), Trigger).IsEventHandled());
	Shown->Advance(0.0f);
	TestEqual(TEXT("trigger"), Shown->GetNumber(TEXT("trigger")), 0.8f);
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriTypingTest, "Zuri.Typing", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/** typing.zur: `field`, a TextInput with a Focus: typed into, Shift and an arrow select, the selection copied. */
bool FZuriTypingTest::RunTest(const FString& Parameters)
{
	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), ImportScene(*this, TEXT("typing.zur")));
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	TestFalse(TEXT("nothing to type into"), Instance->IsTyping() || Instance->TypeText(TEXT("x")));
	TestTrue(TEXT("focused by name"), Instance->Focus(TEXT("field")) && Instance->IsTyping());
	TestTrue(TEXT("typed"), Instance->TypeText(TEXT("hi")));
	FVector2D Caret;
	float Height = 0.0f;
	Instance->Advance(0.0f);
	// (Drawn, at twice the artboard's size: the caret is on the texture, in its pixels.)
	Instance->Render(200, 80);
	// (The field's font is a Devanagari subset: "hi" has no glyphs there and takes no room.)
	TestTrue(TEXT("the caret, in the field"), Instance->GetCaret(Caret, Height) && Caret.X >= 10.0f && Caret.Y >= 10.0f && Height > 20.0f);
	TestTrue(TEXT("Shift and an arrow"), Instance->EditKey(TEXT("ArrowLeft"), 1, 8));
	TestFalse(TEXT("Tab is not the input's"), Instance->EditKey(TEXT("Tab"), 0, 8));
	TestEqual(TEXT("the selection"), Instance->GetSelectedText(), FString(TEXT("i")));
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriFocusTest, "Zuri.Focus", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/** focus.zur: a and b can have the keyboard's focus; Enter, heard on b alone, adds 1 to n. Tab goes round, through the instance and the widget. */
bool FZuriFocusTest::RunTest(const FString& Parameters)
{
	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), ImportScene(*this, TEXT("focus.zur")));
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	TestTrue(TEXT("nothing has focus"), Instance->GetFocused().IsEmpty());
	TestTrue(TEXT("Tab: a"), Instance->FocusNext() && Instance->GetFocused() == TEXT("a"));
	TestFalse(TEXT("Enter is b's"), Instance->Key(TEXT("Enter"), true));
	TestTrue(TEXT("Tab: b"), Instance->FocusNext() && Instance->GetFocused() == TEXT("b"));
	TestTrue(TEXT("Enter on b"), Instance->Key(TEXT("Enter"), true));
	TestEqual(TEXT("n"), Instance->GetNumber(TEXT("n")), 1.0f);
	TestFalse(TEXT("past the last the focus leaves the scene"), Instance->FocusNext());
	TestTrue(TEXT("Shift-Tab from nothing: b"), Instance->FocusNext(true) && Instance->GetFocused() == TEXT("b"));
	TestFalse(TEXT("nothing is to the right of b (both are at the origin)"), Instance->FocusToward(FVector2D(1.0, 0.0)));
	TestTrue(TEXT("by name, and off"), Instance->Focus(TEXT("a")) && !Instance->Focus(TEXT("nope")) && Instance->Focus(FString()) && Instance->GetFocused().IsEmpty());

	// The widget's Tab: on to a, then b, then out of the scene (Slate's to move on).
	UZuriWidget* Widget = NewObject<UZuriWidget>();
	Widget->File = ImportScene(*this, TEXT("focus.zur"));
	const TSharedRef<SWidget> SlateWidget = Widget->TakeWidget();
	UZuriInstance* Played = Widget->GetInstance();
	if (!TestNotNull(TEXT("the widget's instance"), Played))
	{
		return false;
	}
	const FGeometry Geometry;
	TestTrue(TEXT("Tab is the scene's"), SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::Tab)).IsEventHandled() && Played->GetFocused() == TEXT("a"));
	SlateWidget->OnKeyUp(Geometry, KeyEvent(EKeys::Tab));
	TestTrue(TEXT("and again"), SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::Tab)).IsEventHandled() && Played->GetFocused() == TEXT("b"));
	SlateWidget->OnKeyUp(Geometry, KeyEvent(EKeys::Tab));
	TestFalse(TEXT("past the last it is Slate's"), SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::Tab)).IsEventHandled());
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriScriptTest, "Zuri.Script", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

/** script.zur doubles `n` (3) through a Luau converter that prints what it got: `out` reads 6, and the print is logged. */
bool FZuriScriptTest::RunTest(const FString& Parameters)
{
#if PLATFORM_LINUX
	// The Linux library is built without scripting (scripts/build-unreal-libs.sh).
	return true;
#endif
	UZuriFile* File = ImportScene(*this, TEXT("script.zur"));
	UZuriInstance* Instance = File ? UZuriInstance::Create(GetTransientPackage(), File, TEXT("S")) : nullptr;
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	AddExpectedErrorPlain(TEXT("print: got"), EAutomationExpectedErrorFlags::Contains, 1);
	Instance->Advance(0.0f);
	TestEqual(TEXT("the converter doubled it"), Instance->GetNumber(TEXT("out")), 6.0f);

	// What the file lets run: off, the value goes on as it is; signed only, this one is not.
	TestFalse(TEXT("a key is 64 hex digits"), File->TrustScriptKey(TEXT("nope")));
	TestTrue(TEXT("a key of 64 hex digits is trusted"), File->TrustScriptKey(FString::ChrN(64, TEXT('a'))));
	TestTrue(TEXT("with a space round it, it is that key"), File->TrustScriptKey(TEXT(" ") + FString::ChrN(64, TEXT('a')) + TEXT("\n")));
	TestEqual(TEXT("and it is listed once"), File->TrustedScriptKeys.Num(), 1);
	TestFalse(TEXT("a call limit of 0 is none"), File->SetScriptLimits(0, 0, 64));
	TestTrue(TEXT("limits a host sets"), File->SetScriptLimits(50, 4, 32) && File->SetScriptLimits(200, 0, 64));
	const auto Out = [this, File](EZuriScripts Scripts, const TCHAR* Said)
	{
		File->SetScripts(Scripts);
		AddExpectedErrorPlain(Said, EAutomationExpectedErrorFlags::Contains, 1);
		UZuriInstance* Other = UZuriInstance::Create(GetTransientPackage(), File, TEXT("S"));
		Other->Advance(0.0f);
		return Other->GetNumber(TEXT("out"));
	};
	TestEqual(TEXT("scripts off"), Out(EZuriScripts::Off, TEXT("scripts are off")), 3.0f);
	TestEqual(TEXT("signed only"), Out(EZuriScripts::Signed, TEXT("not signed")), 3.0f);
	File->SetScripts(EZuriScripts::Source);
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriTextureTest, "Zuri.Texture", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter | EAutomationTestFlags::NonNullRHI)

/** The GPU texture holds what Render drew, both when the texture is new and when it is updated in place. */
bool FZuriTextureTest::RunTest(const FString& Parameters)
{
	AddInfo(FString::Printf(TEXT("Zuri GPU tests run on the %s RHI"), GDynamicRHI->GetName()));

	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), ImportScene(*this, TEXT("button.zur")));
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}

	// The artboard fills the top half of a square, so that a texture which is upside down shows.
	Instance->SetAlignment(EZuriAlignment::TopCenter);
	Instance->Advance(0.0f);
	TestTrue(TEXT("the first frame is drawn"), Instance->Render(320, 320));
	UTexture2D* Texture = Instance->GetTexture();
	TArray<FColor> Gpu = ReadGpuPixels(Texture);
	// Not empty: a failed Render and a failed read are both empty, and would compare equal.
	TestTrue(TEXT("a new texture holds the frame"), Gpu.Num() == 320 * 320 && Gpu == RenderedPixels(*Instance));
	TestEqual(TEXT("button fill, red and blue in place"), PixelAt(Gpu, 320, 100, 80), ButtonBlue);
	TestEqual(TEXT("nothing in the bottom half"), int32(PixelAt(Gpu, 320, 100, 240).A), 0);

	Instance->SetColor(TEXT("accent"), ButtonPink);
	Instance->Advance(0.0f);
	TestTrue(TEXT("the same size is redrawn into the same texture"), Instance->Render(320, 320) && Instance->GetTexture() == Texture);
	Gpu = ReadGpuPixels(Texture);
	TestTrue(TEXT("an updated texture holds the frame"), Gpu.Num() == 320 * 320 && Gpu == RenderedPixels(*Instance));
	TestEqual(TEXT("recolored fill"), PixelAt(Gpu, 320, 100, 80), ButtonPink);
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriCompositorTest, "Zuri.Compositor", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter | EAutomationTestFlags::NonNullRHI)

/**
 * The GPU compositor draws a frame's stream as the CPU renders it: composite.zur (every blend mode
 * over a gradient, a nine-sliced image, one stretched and seen through) at 1.5 times. The CPU's is
 * straight alpha, premultiplied again here to compare: within 3 levels (2, and the round trip).
 */
bool FZuriCompositorTest::RunTest(const FString& Parameters)
{
	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), ImportScene(*this, TEXT("composite.zur")));
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	constexpr int32 Width = 240, Height = 135;
	Instance->Advance(0.0f);
	TestTrue(TEXT("the CPU draws the frame"), Instance->Render(Width, Height));
	UTextureRenderTarget2D* Target = NewObject<UTextureRenderTarget2D>();
	Target->InitCustomFormat(Width, Height, PF_R8G8B8A8, true);
	Target->UpdateResourceImmediate(true);
	const TArray<uint8> Stream = Instance->Record(Width, Height);
	// (What it cannot draw as the runtime would, it refuses, before anything goes to the render thread.)
	TestFalse(TEXT("a stream cut short is refused"), Zuri::DrawStream(TArray<uint8>(Stream.GetData(), 200), Target));
	TestTrue(TEXT("the GPU draws the stream"), Zuri::DrawStream(Stream, Target));
	// (How far apart at the most, both premultiplied: the CPU's is straight, and so the GPU's where
	// bStraight; levels at a soft edge divided by its alpha are not counted twice.)
	const TArray<FColor> Cpu = RenderedPixels(*Instance);
	const auto Farthest = [&Cpu](const TArray<FColor>& Gpu, bool bStraight)
	{
		const auto Pre = [](uint8 V, uint8 A) { return int32((V * A + 127) / 255); };
		int32 Most = Gpu.Num() == Cpu.Num() && !Gpu.IsEmpty() ? 0 : 255;
		for (int32 Index = 0; Most < 255 && Index < Gpu.Num(); Index++)
		{
			const FColor C = Cpu[Index], G = Gpu[Index];
			const auto Off = [&](uint8 V, uint8 W) { return FMath::Abs(Pre(V, C.A) - (bStraight ? Pre(W, G.A) : int32(W))); };
			Most = FMath::Max(Most, FMath::Max(FMath::Max(Off(C.R, G.R), Off(C.G, G.G)), FMath::Max(Off(C.B, G.B), FMath::Abs(int32(C.A) - G.A))));
		}
		return Most;
	};
	const int32 Most = Farthest(ReadGpuPixels(Target), false);
	AddInfo(FString::Printf(TEXT("Zuri compositor: the GPU's frame %d levels from the CPU's at the most"), Most));
	TestTrue(FString::Printf(TEXT("the GPU's frame is the CPU's within 3 levels (%d off)"), Most), Most <= 3);

	// An instance that draws on the GPU: its texture a render target, sRGB, straight alpha, holding
	// the CPU's bytes (both premultiplied to compare: a straight soft edge divides by its alpha).
	UZuriInstance* OnGpu = UZuriInstance::Create(GetTransientPackage(), Instance->GetFile());
	if (!TestNotNull(TEXT("GPU instance"), OnGpu))
	{
		return false;
	}
	OnGpu->SetDrawOnGpu(true);
	OnGpu->Advance(0.0f);
	TestTrue(TEXT("the GPU instance draws"), OnGpu->Render(Width, Height));
	UTextureRenderTarget2D* Drawn = Cast<UTextureRenderTarget2D>(OnGpu->GetShownTexture());
	TestTrue(TEXT("on the GPU, into an sRGB render target"), Drawn && Drawn->IsSRGB() && OnGpu->GetPixels().IsEmpty());
	const int32 Off = Farthest(ReadGpuPixels(Drawn), true);
	AddInfo(FString::Printf(TEXT("Zuri compositor: the GPU instance's texture %d levels from the CPU's at the most"), Off));
	TestTrue(FString::Printf(TEXT("the GPU instance's texture is the CPU's within 3 levels (%d off)"), Off), Off <= 3);

	// Back on the CPU, at another size, then on the GPU again: each its own texture of that size.
	OnGpu->SetDrawOnGpu(false);
	TestTrue(TEXT("back on the CPU at another size"), OnGpu->Render(Width / 2, Height / 2) && OnGpu->GetShownTexture() == OnGpu->GetTexture() && OnGpu->GetTexture()->GetSizeX() == Width / 2);
	OnGpu->SetDrawOnGpu(true);
	TestTrue(TEXT("on the GPU again, at the first size"), OnGpu->Render(Width, Height));
	const UTextureRenderTarget2D* Again = Cast<UTextureRenderTarget2D>(OnGpu->GetShownTexture());
	TestTrue(TEXT("its target of that size"), Again && Again->SizeX == Width && Again->SizeY == Height);
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriModelTest, "Zuri.Model", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter | EAutomationTestFlags::NonNullRHI)

/**
 * model.zur (examples/model.json): the rings model (1,646 triangles) over a gradient, drawn on the
 * GPU (a request of its triangles, into a texture of its own with a depth buffer) as the CPU
 * renders it: an edge's pixels may round otherwise, 0.5 % of them allowed (the web's and Unity's
 * rule), both premultiplied.
 */
bool FZuriModelTest::RunTest(const FString& Parameters)
{
	UZuriFile* File = ImportScene(*this, TEXT("model.zur"));
	UZuriInstance* Instance = File ? UZuriInstance::Create(GetTransientPackage(), File) : nullptr;
	UZuriInstance* OnGpu = File ? UZuriInstance::Create(GetTransientPackage(), File) : nullptr;
	if (!TestNotNull(TEXT("instances"), OnGpu) || !Instance)
	{
		return false;
	}
	constexpr int32 Size = 400;
	Instance->Advance(0.0f);
	TestTrue(TEXT("the CPU draws"), Instance->Render(Size, Size));
	OnGpu->SetDrawOnGpu(true);
	OnGpu->Advance(0.0f);
	TestTrue(TEXT("the GPU instance draws"), OnGpu->Render(Size, Size));
	UTextureRenderTarget2D* Drawn = Cast<UTextureRenderTarget2D>(OnGpu->GetShownTexture());
	if (!TestTrue(TEXT("on the GPU, the model with it"), Drawn && OnGpu->GetPixels().IsEmpty()))
	{
		return false;
	}
	const TArray<FColor> Cpu = RenderedPixels(*Instance), Gpu = ReadGpuPixels(Drawn);
	if (!TestEqual(TEXT("as many pixels"), Gpu.Num(), Cpu.Num()))
	{
		return false;
	}
	const auto Pre = [](uint8 V, uint8 A) { return int32((V * A + 127) / 255); };
	int32 Apart = 0, Most = 0;
	for (int32 Index = 0; Index < Cpu.Num(); Index++)
	{
		const FColor C = Cpu[Index], G = Gpu[Index];
		const auto Off = [&](uint8 V, uint8 W) { return FMath::Abs(Pre(V, C.A) - Pre(W, G.A)); };
		const int32 Far = FMath::Max(FMath::Max(Off(C.R, G.R), Off(C.G, G.G)), FMath::Max(Off(C.B, G.B), FMath::Abs(int32(C.A) - G.A)));
		Apart += Far > 24 ? 1 : 0;
		Most = FMath::Max(Most, Far);
	}
	AddInfo(FString::Printf(TEXT("Zuri models on the GPU: %d pixels more than 24 apart of %d, %d at the most"), Apart, Cpu.Num(), Most));
	TestTrue(FString::Printf(TEXT("the model drawn on the GPU as the CPU renders it (%d pixels apart, %d at the most)"), Apart, Most), Apart <= Cpu.Num() / 200);
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriShaderPaintTest, "Zuri.ShaderPaint", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter | EAutomationTestFlags::NonNullRHI)

/**
 * shader.zur (the Unity package's Tests~/Fixtures/shader.json): a shader paint over the whole
 * artboard, red on its left half, green on its top half, blue its p0 (0.25), half seen through at
 * the bottom right, drawn with the material the importer made of its HLSL. On the CPU it is read
 * back and shown from the next Render (the paint's gray before); on the GPU, in the same frame.
 */
bool FZuriShaderPaintTest::RunTest(const FString& Parameters)
{
	UZuriFile* File = ImportScene(*this, TEXT("shader.zur"));
	if (!File || !TestEqual(TEXT("a material made of its shader"), File->ShaderMaterials.Num(), 1))
	{
		return false;
	}
	constexpr int32 Size = 64;
	// (Each quarter's middle, its rows from the top, straight alpha.)
	const auto Quarters = [this](const TArray<FColor>& Pixels, const TCHAR* When, bool bGray)
	{
		for (const int32 Y : { 1, 3 })
		{
			for (const int32 X : { 1, 3 })
			{
				const int32 Index = (Y * Size / 4) * Size + X * Size / 4;
				const FColor Have = Pixels.IsValidIndex(Index) ? Pixels[Index] : FColor(1, 2, 3, 4);
				const FColor Want = bGray ? FColor(0x80, 0x80, 0x80, 255) : FColor(X == 1 ? 255 : 0, Y == 1 ? 255 : 0, 64, X == 3 && Y == 3 ? 128 : 255);
				const int32 Off = FMath::Max(FMath::Max(FMath::Abs(Have.R - Want.R), FMath::Abs(Have.G - Want.G)), FMath::Max(FMath::Abs(Have.B - Want.B), FMath::Abs(Have.A - Want.A)));
				TestTrue(FString::Printf(TEXT("%s: quarter (%d, %d) is %s, within 2 of %s"), When, X, Y, *Have.ToString(), *Want.ToString()), Off <= 2);
			}
		}
	};
	UZuriInstance* Instance = UZuriInstance::Create(GetTransientPackage(), File);
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}
	Instance->Advance(0.0f);
	TestTrue(TEXT("the CPU draws"), Instance->Render(Size, Size));
	Quarters(RenderedPixels(*Instance), TEXT("before the readback"), true);
	Instance->Advance(0.0f);
	TestTrue(TEXT("the CPU draws again"), Instance->Render(Size, Size));
	Quarters(RenderedPixels(*Instance), TEXT("read back"), false);

	UZuriInstance* OnGpu = UZuriInstance::Create(GetTransientPackage(), File);
	if (!TestNotNull(TEXT("GPU instance"), OnGpu))
	{
		return false;
	}
	OnGpu->SetDrawOnGpu(true);
	OnGpu->Advance(0.0f);
	TestTrue(TEXT("the GPU instance draws"), OnGpu->Render(Size, Size));
	UTextureRenderTarget2D* Drawn = Cast<UTextureRenderTarget2D>(OnGpu->GetShownTexture());
	TestTrue(TEXT("on the GPU"), Drawn && OnGpu->GetPixels().IsEmpty());
	Quarters(Drawn ? ReadGpuPixels(Drawn) : TArray<FColor>(), TEXT("on the GPU"), false);

	// Reimported, the asset holds the new material alone: the last import's is not saved with it.
	const auto Materials = [File]()
	{
		int32 Count = 0;
		ForEachObjectWithOuter(File, [&Count](UObject* Inner) { Count += Inner->IsA<UMaterial>() ? 1 : 0; }, false);
		return Count;
	};
	TestEqual(TEXT("one material in the asset"), Materials(), 1);
	TestEqual(TEXT("reimported"), NewObject<UZuriFileFactory>()->Reimport(File), EReimportResult::Succeeded);
	TestEqual(TEXT("still one material in the asset, and kept"), Materials() * 10 + File->ShaderMaterials.Num(), 11);
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriWidgetTest, "Zuri.Widget", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter | EAutomationTestFlags::NonNullRHI)

/** UZuriWidget drawn by Slate at a layout scale of 2, away from the window's corner, then hovered and clicked through its pointer handlers. */
bool FZuriWidgetTest::RunTest(const FString& Parameters)
{
	UZuriWidget* Widget = NewObject<UZuriWidget>();
	Widget->File = ImportScene(*this, TEXT("button.zur"));
	// The widget is taller than the artboard, which sits at its top, so that a picture which is upside down shows.
	Widget->Alignment = EZuriAlignment::TopCenter;
	Widget->IsFocusable = true;
	UZuriTestEventSink* Sink = NewObject<UZuriTestEventSink>();
	Widget->OnZuriEvent.AddDynamic(Sink, &UZuriTestEventSink::HandleZuriEvent);
	const TSharedRef<SWidget> SlateWidget = Widget->TakeWidget();
	UZuriInstance* Instance = Widget->GetInstance();
	if (!TestNotNull(TEXT("instance"), Instance))
	{
		return false;
	}

	// A window of 640 x 480 pixels at scale 2 is 320 x 240 Slate units. The widget is its lower 320 x 220 units:
	// 640 x 440 pixels, starting 40 pixels down. The artboard covers the widget's upper 640 x 320 pixels.
	const FVector2D WindowSize(640.0, 480.0);
	const TSharedRef<SVirtualWindow> Window = SNew(SVirtualWindow).Size(WindowSize);
	Window->SetContent(SNew(SBox).Padding(FMargin(0.0f, 20.0f, 0.0f, 0.0f))[SlateWidget]);
	Window->Resize(WindowSize);
	// As Slate draws a window: its shader encodes the colors for display, and the target keeps them as written.
	FWidgetRenderer* Renderer = new FWidgetRenderer(/*bUseGammaCorrection*/ true);
	UTextureRenderTarget2D* Target = NewObject<UTextureRenderTarget2D>();
	Target->ClearColor = FLinearColor::Transparent;
	Target->InitCustomFormat(640, 480, PF_B8G8R8A8, /*bForceLinearGamma*/ true);
	Target->UpdateResourceImmediate(true);
	FHittestGrid Grid;
	// Painting ticks the widget, which advances and redraws the instance.
	const auto Draw = [&](float Scale = 2.0f)
	{
		Renderer->DrawWindow(Target, Grid, Window, Scale, WindowSize, 1.0f / 60.0f);
		return ReadGpuPixels(Target);
	};

	TArray<FColor> Pixels = Draw();
	TestTrue(TEXT("the instance is drawn at the widget's size in pixels"), Instance->GetRenderSize() == FIntPoint(640, 440));
	TestNearColor(*this, TEXT("button fill"), PixelAt(Pixels, 640, 200, 200), ButtonBlue);
	TestEqual(TEXT("nothing above the widget"), int32(PixelAt(Pixels, 640, 200, 20).A), 0);
	TestEqual(TEXT("the artboard starts at the widget's top"), int32(PixelAt(Pixels, 640, 20, 60).A), 255);
	TestEqual(TEXT("nothing below the artboard"), int32(PixelAt(Pixels, 640, 200, 460).A), 0);

	Instance->SetColor(TEXT("accent"), ButtonPink);
	TestNearColor(*this, TEXT("recolored fill"), PixelAt(Draw(), 640, 200, 200), ButtonPink);

	// Window pixel (200, 240) is pixel (200, 200) of the instance, inside the button. A handler that left out the
	// layout scale or the widget's offset would send a point outside the button.
	const FVector2f Inside(200.0f, 240.0f);
	const TArray<FWidgetAndPointer> Hit = Grid.GetBubblePath(Inside, 0.0f, false);
	if (!TestTrue(TEXT("the widget is hit-testable"), Hit.Num() > 0 && Hit.Last().Widget == SlateWidget))
	{
		BeginCleanup(Renderer);
		return false;
	}
	const FGeometry Geometry = Hit.Last().Geometry;
	const auto Mouse = [](FVector2f Position)
	{
		return FPointerEvent(0, Position, Position, TSet<FKey>{ EKeys::LeftMouseButton }, EKeys::LeftMouseButton, 0.0f, FModifierKeysState());
	};

	SlateWidget->OnMouseEnter(Geometry, Mouse(Inside));
	TestTrue(TEXT("the pointer hovers the button"), Instance->GetBool(TEXT("hover")));
	const FReply Down = SlateWidget->OnMouseButtonDown(Geometry, Mouse(Inside));
	TestTrue(TEXT("the left button presses it"), Down.IsEventHandled() && Instance->GetBool(TEXT("pressed")));
	TestTrue(TEXT("and gives a focusable widget the keyboard focus"), SlateWidget->SupportsKeyboardFocus() && Down.GetUserFocusRecepient() == SlateWidget);
	TestTrue(TEXT("and releases it"), SlateWidget->OnMouseButtonUp(Geometry, Mouse(Inside)).IsEventHandled() && !Instance->GetBool(TEXT("pressed")));
	// Another button is not the scene's: it presses nothing, and the widget leaves the event to Slate.
	const FPointerEvent RightButton(0, Inside, Inside, TSet<FKey>{ EKeys::RightMouseButton }, EKeys::RightMouseButton, 0.0f, FModifierKeysState());
	TestFalse(TEXT("the right button does not press"), SlateWidget->OnMouseButtonDown(Geometry, RightButton).IsEventHandled() || Instance->GetBool(TEXT("pressed")));
	TestFalse(TEXT("nor is its release one"), SlateWidget->OnMouseButtonUp(Geometry, RightButton).IsEventHandled());
	// Slate then tells the widget that the capture it gave back has ended: that is not the pointer leaving.
	SlateWidget->OnMouseCaptureLost(FCaptureLostEvent(0, 0));
	TestTrue(TEXT("the pointer still hovers the button after the release"), Instance->GetBool(TEXT("hover")));
	TestEqual(TEXT("clicks"), Instance->GetNumber(TEXT("clicks")), 1.0f);
	Draw();
	TestTrue(TEXT("the click's event reaches the widget's delegate"), Sink->Events == TArray<FName>{ FName(TEXT("clicked")) });
	SlateWidget->OnMouseMove(Geometry, Mouse(FVector2f(20.0f, 60.0f)));
	TestFalse(TEXT("the pointer leaves the button"), Instance->GetBool(TEXT("hover")));

	// A touch, as Slate hands it to the mouse handlers.
	const FPointerEvent Touch(0u, 0u, Inside, Inside, 1.0f, true);
	SlateWidget->OnMouseButtonDown(Geometry, Touch);
	TestTrue(TEXT("a touch presses the button"), Instance->GetBool(TEXT("pressed")) && Instance->GetBool(TEXT("hover")));
	SlateWidget->OnMouseButtonUp(Geometry, Touch);
	TestEqual(TEXT("clicks after the touch"), Instance->GetNumber(TEXT("clicks")), 2.0f);
	TestFalse(TEXT("a lifted finger hovers over nothing"), Instance->GetBool(TEXT("hover")));

	// Keys, which Slate gives to the widget that has the keyboard focus: Enter clicks the button.
	TestTrue(TEXT("Enter is the scene's"), SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::Enter)).IsEventHandled());
	TestEqual(TEXT("clicks after Enter"), Instance->GetNumber(TEXT("clicks")), 3.0f);
	TestFalse(TEXT("a key the scene does not wait for is left to Slate"), SlateWidget->OnKeyDown(Geometry, KeyEvent(EKeys::Tab)).IsEventHandled());
	TestEqual(TEXT("clicks after Tab"), Instance->GetNumber(TEXT("clicks")), 3.0f);

	// At scale 1 the widget is 640 x 460 pixels, starting 20 pixels down: a new size, so a new texture for the brush.
	Pixels = Draw(1.0f);
	TestTrue(TEXT("a new layout scale is a new size in pixels"), Instance->GetRenderSize() == FIntPoint(640, 460));
	TestNearColor(*this, TEXT("button fill in the new texture"), PixelAt(Pixels, 640, 200, 180), ButtonPink);

	BeginCleanup(Renderer);
	return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FZuriComponentTest, "Zuri.Component", EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter | EAutomationTestFlags::NonNullRHI)

/** UZuriComponent beside a mesh: the mesh's dynamic material gets the instance's texture and shows its pixels. */
bool FZuriComponentTest::RunTest(const FString& Parameters)
{
	FTestWorldWrapper WorldWrapper;
	if (!WorldWrapper.CreateTestWorld(EWorldType::Game) || !WorldWrapper.BeginPlayInTestWorld())
	{
		WorldWrapper.ForwardErrorMessages(this);
		return false;
	}
	UWorld* World = WorldWrapper.GetTestWorld();

	// An unlit material whose color is the texture parameter.
	UMaterial* Material = NewObject<UMaterial>();
	Material->SetShadingModel(MSM_Unlit);
	UMaterialExpressionTextureSampleParameter2D* Sample = NewObject<UMaterialExpressionTextureSampleParameter2D>(Material);
	Sample->ParameterName = TEXT("ZuriTexture");
	Material->GetExpressionCollection().AddExpression(Sample);
	Material->GetEditorOnlyData()->EmissiveColor.Connect(0, Sample);
	Material->PostEditChange();
	GShaderCompilingManager->FinishAllCompilation();

	AStaticMeshActor* Actor = World->SpawnActor<AStaticMeshActor>();
	UStaticMeshComponent* Mesh = Actor->GetStaticMeshComponent();
	Mesh->SetMobility(EComponentMobility::Movable);
	Mesh->SetStaticMesh(LoadObject<UStaticMesh>(nullptr, TEXT("/Engine/BasicShapes/Plane.Plane")));
	UMaterialInstanceDynamic* Dynamic = Mesh->CreateDynamicMaterialInstance(0, Material);

	UZuriComponent* Component = NewObject<UZuriComponent>(Actor);
	Component->File = ImportScene(*this, TEXT("button.zur"));
	Component->TextureSize = FIntPoint(320, 160);
	Component->Material = Dynamic;
	// The actor is playing, so registering the component begins its play.
	Component->RegisterComponent();
	UZuriInstance* Instance = Component->GetInstance();
	if (!TestNotNull(TEXT("play begins with an instance"), Instance))
	{
		return false;
	}

	UTextureRenderTarget2D* Target = UKismetRenderingLibrary::CreateRenderTarget2D(World, 320, 160, RTF_RGBA8_SRGB);
	const auto Draw = [&]()
	{
		UKismetRenderingLibrary::DrawMaterialToRenderTarget(World, Target, Dynamic);
		return ReadGpuPixels(Target);
	};
	const auto BoundTexture = [&]()
	{
		UTexture* Bound = nullptr;
		Dynamic->GetTextureParameterValue(FName(TEXT("ZuriTexture")), Bound);
		return Bound;
	};

	WorldWrapper.TickTestWorld();
	TestTrue(TEXT("a tick gives the material the instance's texture"), Instance->GetTexture() && BoundTexture() == Instance->GetTexture());
	TestNearColor(*this, TEXT("the material shows the button"), PixelAt(Draw(), 320, 100, 80), ButtonBlue);

	Instance->SetColor(TEXT("accent"), ButtonPink);
	WorldWrapper.TickTestWorld();
	TestNearColor(*this, TEXT("the material shows a redrawn frame"), PixelAt(Draw(), 320, 100, 80), ButtonPink);

	UTexture* Small = BoundTexture();
	Component->TextureSize = FIntPoint(640, 320);
	WorldWrapper.TickTestWorld();
	TestTrue(TEXT("a new size gives the material the new texture"), BoundTexture() != Small && BoundTexture() == Instance->GetTexture() && Instance->GetRenderSize() == FIntPoint(640, 320));
	TestNearColor(*this, TEXT("the material shows the new texture"), PixelAt(Draw(), 320, 100, 80), ButtonPink);
	return true;
}

#endif
