#pragma once

#include "CoreMinimal.h"
#include "Templates/UniquePtr.h"
#include "UObject/Object.h"
#include "UObject/ObjectPtr.h"

#include "ZuriInstance.generated.h"

class UAudioComponent;
class UMaterialInstanceDynamic;
class USoundWave;
class UTexture;
class UTexture2D;
class UTextureRenderTarget2D;
class UZuriFile;
struct ZuriInstance;

/** How an artboard is placed in a render target of a different shape. */
UENUM(BlueprintType)
enum class EZuriFit : uint8
{
	/** Scale uniformly so the whole artboard is visible. */
	Contain,
	/** Scale uniformly so the artboard covers the target, cropping the overflow. */
	Cover,
	/** Stretch to the target, ignoring the aspect ratio. */
	Fill,
	/** No scaling: the artboard keeps its own size. */
	None,
	/** Scale uniformly so the artboard is as wide as the target. */
	FitWidth,
	/** Scale uniformly so the artboard is as tall as the target. */
	FitHeight,
	/** Contain when the artboard is larger than the target, its own size otherwise. */
	ScaleDown,
};

/** Where the artboard sits in the room a fit leaves over, or which part of it shows when it overflows the target. */
UENUM(BlueprintType)
enum class EZuriAlignment : uint8
{
	Center,
	TopLeft,
	TopCenter,
	TopRight,
	CenterLeft,
	CenterRight,
	BottomLeft,
	BottomCenter,
	BottomRight,
};

/** The type of a view-model property. */
UENUM(BlueprintType)
enum class EZuriPropertyType : uint8
{
	Number,
	Bool,
	Trigger,
	Color,
	String,
	/** One of the property's Options: a number by its position (from 0), a string by its name. */
	Enum,
};

/** One view-model property of an artboard. */
USTRUCT(BlueprintType)
struct FZuriProperty
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Zuri")
	FString Name;

	UPROPERTY(BlueprintReadOnly, Category = "Zuri")
	EZuriPropertyType Type = EZuriPropertyType::Number;

	/** The names of an enum property's Options, in order; empty for the other types. */
	UPROPERTY(BlueprintReadOnly, Category = "Zuri")
	TArray<FString> Options;
};

DECLARE_DYNAMIC_MULTICAST_DELEGATE_OneParam(FOnZuriEvent, FName, EventName);
DECLARE_DYNAMIC_MULTICAST_DELEGATE_TwoParams(FOnZuriSound, USoundWave*, Sound, float, Volume);
DECLARE_DYNAMIC_MULTICAST_DELEGATE_FiveParams(FOnZuriSoundHow, USoundWave*, Sound, float, Volume, float, Pitch, bool, bLoop, bool, bStops);
DECLARE_DYNAMIC_MULTICAST_DELEGATE_TwoParams(FOnZuriUrl, FName, EventName, const FString&, Url);

/** Releases a runtime instance handle. */
struct FZuriInstanceDeleter
{
	ZURI_API void operator()(ZuriInstance* Handle) const;
};

/**
 * One playing copy of an artboard, drawn into a texture.
 *
 * Each frame call Advance and then Render; Render does nothing when the picture has not changed.
 * UZuriWidget and UZuriComponent do this for you. Property and event names are case sensitive.
 * Use an instance on the game thread only.
 */
UCLASS(BlueprintType)
class ZURI_API UZuriInstance : public UObject
{
	GENERATED_BODY()

public:
	/**
	 * Creates an instance of a file's artboard and starts its first state machine, or failing that its first animation.
	 * @param Artboard Name of the artboard; empty for the first one.
	 * @return null, with the reason in the log, if the file is invalid or has no such artboard.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri", meta = (DisplayName = "Create Zuri Instance", DefaultToSelf = "Outer"))
	static UZuriInstance* Create(UObject* Outer, UZuriFile* File, const FString& Artboard = TEXT(""));

	/** Like Create, choosing the artboard by its index in the file. */
	UFUNCTION(BlueprintCallable, Category = "Zuri", meta = (DisplayName = "Create Zuri Instance By Index", DefaultToSelf = "Outer"))
	static UZuriInstance* CreateByIndex(UObject* Outer, UZuriFile* File, int32 ArtboardIndex);

	/** The file this instance was created from. */
	UFUNCTION(BlueprintPure, Category = "Zuri")
	UZuriFile* GetFile() const { return File; }

	/** Size of the artboard in its own units. */
	UFUNCTION(BlueprintPure, Category = "Zuri")
	FVector2D GetArtboardSize() const;

	UFUNCTION(BlueprintPure, Category = "Zuri|Playback")
	TArray<FString> GetStateMachineNames() const;

	UFUNCTION(BlueprintPure, Category = "Zuri|Playback")
	TArray<FString> GetAnimationNames() const;

	/**
	 * Plays the state machine called Name, or failing that the animation called Name.
	 * An empty name plays the first state machine, or failing that the first animation.
	 * @return false if nothing has that name.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Playback")
	bool Play(const FString& Name = TEXT(""));

	/**
	 * Jumps the animation that is playing to Seconds on its timeline; the next Advance (0 is fine) shows it.
	 * Nested artboards restart and run to the same time.
	 * @return false if no animation is playing directly: a state machine has no single timeline.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Playback")
	bool Seek(float Seconds);

	/** The object id of the state each layer of the playing state machine is in, -1 for none. Empty unless a state machine is playing. */
	UFUNCTION(BlueprintPure, Category = "Zuri|Playback")
	TArray<int32> GetLayerStates() const;

	/**
	 * Advances time and broadcasts the events emitted since the last call.
	 * @return true if the picture may have changed.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Playback")
	bool Advance(float DeltaSeconds);

	/**
	 * Draws into the texture at Width x Height pixels. Skipped when nothing has changed since the last draw at that size.
	 * @return true if the texture was redrawn. A different size replaces the texture, so read GetTexture again.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Rendering")
	bool Render(int32 Width, int32 Height);

	/**
	 * A frame of Width x Height as a stream of rows and paints (raster::Stream::encode in zuri-core),
	 * for a compositor: what Render would draw, not drawn. Zuri::DrawStream draws it on the GPU.
	 * Empty where the runtime refuses the size.
	 */
	TArray<uint8> Record(int32 Width, int32 Height) const;

	/** The texture the CPU draws into: sRGB, straight alpha. Null until the first Render (on the CPU). */
	UFUNCTION(BlueprintPure, Category = "Zuri|Rendering")
	UTexture2D* GetTexture() const { return Texture; }

	/**
	 * The texture the last frame is in, what to show: GetTexture's, or, with SetDrawOnGpu, a
	 * UTextureRenderTarget2D the GPU drew (sRGB, straight alpha, as the CPU's). Null until the first Render.
	 */
	UFUNCTION(BlueprintPure, Category = "Zuri|Rendering")
	UTexture* GetShownTexture() const;

	/**
	 * Whether Render draws on the GPU (Zuri::DrawStream into a render target) where it can: SM5
	 * (Metal is what it is tried on so far); a frame it cannot draw there, the CPU draws. Off unless
	 * set. Shader paints are drawn there too (no readback), and GetPixels is empty there.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Rendering")
	void SetDrawOnGpu(bool bOnGpu);

	UFUNCTION(BlueprintPure, Category = "Zuri|Rendering")
	bool GetDrawOnGpu() const { return bDrawOnGpu; }

	UFUNCTION(BlueprintPure, Category = "Zuri|Rendering")
	EZuriFit GetFit() const { return Fit; }

	UFUNCTION(BlueprintCallable, Category = "Zuri|Rendering")
	void SetFit(EZuriFit InFit);

	UFUNCTION(BlueprintPure, Category = "Zuri|Rendering")
	EZuriAlignment GetAlignment() const { return Alignment; }

	UFUNCTION(BlueprintCallable, Category = "Zuri|Rendering")
	void SetAlignment(EZuriAlignment InAlignment);

	/** Size in pixels of the last Render. */
	FIntPoint GetRenderSize() const { return RenderSize; }

	/** Pixels of the last Render: RGBA8, straight alpha, rows top to bottom. */
	TConstArrayView<uint8> GetPixels() const { return Pixels; }

	/** The artboard's view-model properties. */
	UFUNCTION(BlueprintPure, Category = "Zuri|View Model")
	TArray<FZuriProperty> GetProperties() const;

	/**
	 * The view-model properties of a nested artboard, by its path: "card" is the artboard nested under that
	 * name, "rows" what every copy of a list has (also while it has none), "rows/2" its third copy. Empty
	 * where nothing is nested by that path, which a copy that is not there is too. Each is set as the path,
	 * "/" and its name.
	 */
	UFUNCTION(BlueprintPure, Category = "Zuri|View Model")
	TArray<FZuriProperty> GetPropertiesIn(const FString& Artboard) const;

	/**
	 * Whether there is a view-model property called Name. Name can be a path into a nested artboard:
	 * "card/title" is the property "title" of the artboard nested under the name "card". Every getter and
	 * setter here takes such a path; Get Properties lists the outer artboard's, Get Properties In those
	 * of one nested in it.
	 */
	UFUNCTION(BlueprintPure, Category = "Zuri|View Model")
	bool HasProperty(const FString& Name) const;

	/**
	 * Setters return false, and warn in the log, if the artboard has no property called Name.
	 * For an enum property the number is the position of an Option, from 0.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|View Model")
	bool SetNumber(const FString& Name, float Value);

	/** Getters return a zero value if the artboard has no property called Name. */
	UFUNCTION(BlueprintPure, Category = "Zuri|View Model")
	float GetNumber(const FString& Name) const;

	UFUNCTION(BlueprintCallable, Category = "Zuri|View Model")
	bool SetBool(const FString& Name, bool bValue);

	UFUNCTION(BlueprintPure, Category = "Zuri|View Model")
	bool GetBool(const FString& Name) const;

	UFUNCTION(BlueprintCallable, Category = "Zuri|View Model")
	bool SetColor(const FString& Name, FLinearColor Color);

	/** Sets a color property from an sRGB color, exactly as authored. */
	bool SetColor(const FString& Name, FColor Color);

	UFUNCTION(BlueprintPure, Category = "Zuri|View Model")
	FLinearColor GetColor(const FString& Name) const;

	/** For an enum property the string is the name of an Option; any other name is refused. */
	UFUNCTION(BlueprintCallable, Category = "Zuri|View Model")
	bool SetString(const FString& Name, const FString& Value);

	/** A string property's text, or the name of the Option an enum property is on. */
	UFUNCTION(BlueprintPure, Category = "Zuri|View Model")
	FString GetString(const FString& Name) const;

	UFUNCTION(BlueprintCallable, Category = "Zuri|View Model")
	bool FireTrigger(const FString& Name);

	/**
	 * Pointer input, in pixels of the last Render with the origin at the top left. A press that
	 * moves a Layout that scrolls is a scroll, and until it is let go the scene's Listeners hear
	 * only that the pointer has left. Call PointerUp or PointerExit for every PointerDown: until
	 * then the press is open and the Layouts it holds follow every PointerMove.
	 *
	 * The scene has one pointer and one button, and the runtime keeps to them: with several
	 * (fingers, a mouse and its buttons), pass each one's events with its Pointer, your number for
	 * it, and the Button that went down or up (0 is the primary one). A press begins when a primary
	 * button goes down and ends when it goes up or its pointer leaves; meanwhile no other pointer
	 * is the scene's. Each call returns whether the event was the scene's.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool PointerMove(FVector2D Position, int32 Pointer = 0);

	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool PointerDown(FVector2D Position, int32 Pointer = 0, int32 Button = 0);

	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool PointerUp(FVector2D Position, int32 Pointer = 0, int32 Button = 0);

	/** The pointer left the surface. */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool PointerExit(int32 Pointer = 0);

	/**
	 * How far, in pixels of the last Render, a press may go along a Layout that scrolls before the
	 * Layout goes with it and the press is a scroll, no longer a tap. 8 until set. Give a finger
	 * more than a mouse, and a dense screen more pixels; a negative number is not taken. It is
	 * this instance's: set it again on a new one.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	void SetDragThreshold(float Distance);

	/**
	 * The wheel was turned with the pointer at Position: Scroll is how far to go, in pixels of the
	 * last Render, down and to the right being further into the content. The innermost Layout
	 * there that scrolls along it and has further to go that way goes by it. Returns whether a
	 * Layout moved: where none did, the wheel is for what is around the scene.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool Wheel(FVector2D Position, FVector2D Scroll);

	/**
	 * A key went down or up, for the scene's keyDown and keyUp listeners.
	 * @param KeyName The key as the web's KeyboardEvent.key names it, case sensitive: "Enter", "Escape", "Tab",
	 * "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Backspace", "Delete", "Home", "End", "PageUp", "PageDown",
	 * " " for space, or the character typed, such as "a", "A" or "1".
	 * @return true if a listener reacted; the next Advance and Render show it.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool Key(const FString& KeyName, bool bDown);

	/**
	 * A key's press for the TextInput that has the focus, with the keys held: Modifiers as Rive's KeyModifiers (Shift 1,
	 * Ctrl 2, Alt 4, Meta 8), System the one that is the system's (Meta 8 on a Mac, Ctrl 2 elsewhere). True where it took
	 * it (the arrows, Home, End, Backspace, Delete, Shift to select, the system key's A); the listeners are not told: give
	 * a key it did not take to Key. The widget does this.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool EditKey(const FString& KeyName, int32 Modifiers, int32 System);

	/** Whether a TextInput has the focus: what is typed goes to it (TypeText), and a keyboard on the screen should show. */
	UFUNCTION(BlueprintPure, Category = "Zuri|Input")
	bool IsTyping() const;

	/**
	 * Where the caret of the TextInput that has the focus is on the texture, as last drawn: its top's x and y and its
	 * height, in the texture's pixels (where an input method's window goes). False where none has the focus.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool GetCaret(FVector2D& Position, float& Height);

	/** Text typed, or pasted, into the TextInput that has the focus, in place of what is selected there. False where none has it, or none of it fits. The widget does this. */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool TypeText(const FString& Text);

	/** What is selected in the TextInput that has the focus, for a copy: empty for none (or one that is obscured). */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	FString GetSelectedText();

	/**
	 * A gamepad came, for the scene's gamepad listeners: your number for it, whether it is laid out as the standard
	 * gamepad (W3C's: docs/user/format.md, "gamepad"), its buttons' values (0 to 1) and axes' (-1 to 1). The widget does
	 * this for Slate's gamepads.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	void GamepadConnected(int32 Id, bool bStandard, const TArray<float>& Buttons, const TArray<float>& Axes);

	/**
	 * What changed on gamepad Id (changes only: a button at half or more is a press each time, as Rive's): each an axis
	 * or a button (Axis), which (Index) and its value now (Value). True where a gamepad listener hears one of those buttons
	 * (down or up) or axes (as Key's); false too where the gamepad never came, or a change names a button or an axis it has not (none is taken then).
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool GamepadUpdate(int32 Id, const TArray<bool>& Axis, const TArray<int32>& Index, const TArray<float>& Value);

	/** Gamepad Id went. */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	void GamepadDisconnected(int32 Id);

	/**
	 * Tab (bBack: Shift-Tab): the keyboard's focus goes on to the next object with a Focus that Tab stops at. The
	 * widget does this for Tab.
	 * @return true while the focus is in the scene after it (a scope's "stop" edge may keep it); false where it left
	 * the scene, past the last (nothing has focus): move your own focus on.
	 */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool FocusNext(bool bBack = false);

	/** An arrow key: the focus goes to the nearest object Tab stops at the way Direction points on the screen (y down; with nothing focused, the first). @return false where none is that way. */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool FocusToward(FVector2D Direction);

	/** Gives the focus to the object named Name (one with a Focus); an empty name takes it off everything. @return false where none can have it. */
	UFUNCTION(BlueprintCallable, Category = "Zuri|Input")
	bool Focus(const FString& Name);

	/** The name of the object that has the keyboard's focus: empty for none (or for one without a name). */
	UFUNCTION(BlueprintPure, Category = "Zuri|Input")
	FString GetFocused() const;

	/** Broadcast from Advance for each event the state machine emitted. */
	UPROPERTY(BlueprintAssignable, Category = "Zuri")
	FOnZuriEvent OnZuriEvent;

	/**
	 * While OnZuriEvent is being broadcast: which nested artboard reported that event, as a path the
	 * getters and setters take, always with the copy's number ("rows/2" is the third copy of the list
	 * "rows"). Empty for the artboard's own, and between events.
	 */
	UFUNCTION(BlueprintPure, Category = "Zuri")
	const FString& GetEventSource() const { return EventSource; }

	/**
	 * Whether Advance leaves the sounds of events unplayed. They are played as 2D sounds, in a game world
	 * only (not in the UMG designer), so mute the instance to play them your own way from OnZuriSound. At
	 * their pitch (as far as the project's audio settings let it go, 0.4 to 2 by default), over and over where
	 * the event says (until an event that stops it, or StopLoops; muted, it stops at the next Advance and plays again
	 * at the first unmuted one), and an event that stops a sound stops it.
	 */
	UPROPERTY(BlueprintReadWrite, Category = "Zuri")
	bool bMuted = false;

	/**
	 * Broadcast from Advance, before OnZuriEvent, for each event that has a sound, muted or not:
	 * the sound and its volume, 0 to 1. To play it at a place in the world, say, mute the instance and play it from here.
	 */
	UPROPERTY(BlueprintAssignable, Category = "Zuri")
	FOnZuriSound OnZuriSound;

	/**
	 * Broadcast from Advance, with OnZuriSound, for each event that has a sound, muted or not, and for each that stops
	 * its sound (bStops, which OnZuriSound is not told of): how fast (0.25 to 4) and whether over and over, to play the
	 * sounds your own way.
	 */
	UPROPERTY(BlueprintAssignable, Category = "Zuri")
	FOnZuriSoundHow OnZuriSoundHow;

	/** Stops what this instance plays over and over. The component and the widget call it as they let go of the instance. */
	UFUNCTION(BlueprintCallable, Category = "Zuri")
	void StopLoops()
	{
		Wanted.Reset();
		StopSounds(nullptr, true);
	}

	/** Stops what plays over and over until the next Advance that is not muted, which plays it again (a widget off the screen). */
	void HushLoops()
	{
		StopSounds(nullptr, true);
		bSilenced = true;
	}

	/**
	 * Whether Advance opens the address of an event that has one (an Event with a `url`) in the system's
	 * browser, in a game world: http and https only. Off unless set.
	 */
	UPROPERTY(BlueprintReadWrite, Category = "Zuri")
	bool bOpenUrls = false;

	/** Broadcast from Advance, after OnZuriEvent, for each event that asks for an address to be opened, opened or not. */
	UPROPERTY(BlueprintAssignable, Category = "Zuri")
	FOnZuriUrl OnZuriUrl;

	/** Names of the events OnZuriEvent can report: the artboard's own and those of artboards nested in it. */
	UFUNCTION(BlueprintPure, Category = "Zuri")
	TArray<FString> GetDeclaredEvents() const;

	/**
	 * The value an object draws with, after animation and binds, for a schema property key: numbers, bools and enums.
	 * Object ids are file indices. @return false if the object has no such property.
	 */
	bool GetObjectProperty(uint32 Object, uint32 Key, float& OutValue) const;

	/** Like GetObjectProperty, for color properties. */
	bool GetObjectPropertyColor(uint32 Object, uint32 Key, FColor& OutColor) const;

	//~ Begin UObject
	virtual void BeginDestroy() override;
	//~ End UObject

private:
	bool PointerEvent(uint32 Kind, FVector2D Position, int32 Pointer, int32 Button = 0);

	/** Warns that the artboard has no Type property called Name; setters report failure through it. */
	bool WarnIfMissing(bool bFound, const TCHAR* Type, const FString& Name, bool bSetting = false) const;

	TUniquePtr<ZuriInstance, FZuriInstanceDeleter> Handle;

	UPROPERTY()
	TObjectPtr<UZuriFile> File;

	/** The file's sounds as they were when this instance was made: it goes on playing that version after a reimport, whose sounds have other ids. */
	UPROPERTY()
	TMap<uint32, TObjectPtr<USoundWave>> Sounds;

	/** What plays the sounds of its events, each with its wave and whether it plays over and over: an event that stops a sound stops these. */
	TArray<TTuple<USoundWave*, TWeakObjectPtr<UAudioComponent>, bool>> Playing;

	/** The sounds the scene asked to play over and over (until an event stops one), each with its volume and
	 * pitch: what plays while the instance is not muted. */
	TMap<USoundWave*, TPair<float, float>> Wanted;

	/** Whether what the scene plays over and over is stopped (muted, or its widget off the screen), to play again. */
	bool bSilenced = false;

	/** Plays Sound as a 2D sound, kept in Playing (and, over and over, in Loops). */
	void Spawn(const UWorld* World, USoundWave* Sound, float Volume, float Pitch, bool bLoop);

	/** What plays over and over, held while it does (nothing else holds a spawned sound that does not end by itself). */
	UPROPERTY(Transient)
	TArray<TObjectPtr<UAudioComponent>> Loops;


	/** Stops what plays Sound (every sound, where null), or only what plays over and over. */
	void StopSounds(const USoundWave* Sound, bool bLoopsOnly);

	UPROPERTY(Transient)
	TObjectPtr<UTexture2D> Texture;

	/** The file's shader paints' materials as this instance draws them (its values set), by shader asset. */
	UPROPERTY(Transient)
	TMap<uint32, TObjectPtr<UMaterialInstanceDynamic>> ShaderMaterials;

	/** Each shader paint's textures, by ShaderPaint: its color, its alpha, and the two put together
	 * (what the CPU reads back, or the compositor samples). */
	UPROPERTY(Transient)
	TMap<uint32, TObjectPtr<UTextureRenderTarget2D>> ShaderColors;
	UPROPERTY(Transient)
	TMap<uint32, TObjectPtr<UTextureRenderTarget2D>> ShaderAlphas;
	UPROPERTY(Transient)
	TMap<uint32, TObjectPtr<UTextureRenderTarget2D>> ShaderPaints;

	/**
	 * Draws the shader paints the last render or record saw, with the file's materials. On the GPU
	 * each is said to be drawn there: true where one's texture is made anew, which a frame recorded
	 * before has in its own color (record it again). For the CPU each is read back and handed to the
	 * runtime: the next Render shows it.
	 */
	bool DrawShaderPaints(bool bOnGpu);
	/** Whether DrawShaderPaints last drew them for the GPU. */
	bool bShaderPaintsOnGpu = false;

	/** Each 3D Model the last record drew on the GPU, its texture by key; and each picture they are painted with, by image asset. */
	UPROPERTY(Transient)
	TMap<uint32, TObjectPtr<UTextureRenderTarget2D>> ModelTextures;
	UPROPERTY(Transient)
	TMap<uint32, TObjectPtr<UTexture2D>> ModelPictures;
	/** Draws the 3D Models the last record asked for (a texture not asked for let go). */
	void DrawModels();

	/** What the GPU draws into, with bDrawOnGpu; bDrawnOnGpu, whether the last frame is there. */
	UPROPERTY(Transient)
	TObjectPtr<UTextureRenderTarget2D> Target;
	bool bDrawOnGpu = false;
	bool bDrawnOnGpu = false;

	TArray<uint8> Pixels;
	FIntPoint RenderSize = FIntPoint::ZeroValue;
	EZuriFit Fit = EZuriFit::Contain;
	EZuriAlignment Alignment = EZuriAlignment::Center;

	/** Something changed since the last successful Render. */
	bool bDirty = true;

	/** Which nested artboard reported the event OnZuriEvent is being broadcast for (see GetEventSource). */
	FString EventSource;
};
