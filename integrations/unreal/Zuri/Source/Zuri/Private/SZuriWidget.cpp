#include "SZuriWidget.h"

#include "Engine/Texture2D.h"
#include "Framework/Application/SlateApplication.h"
#include "HAL/PlatformApplicationMisc.h"
#include "Input/Events.h"
#include "Input/Reply.h"
#include "InputCoreTypes.h"
#include "Layout/Geometry.h"
#include "Rendering/DrawElements.h"
#include "Styling/WidgetStyle.h"
#include "Types/SlateConstants.h"
#include "ZuriInstance.h"

void SZuriWidget::Construct(const FArguments& InArgs)
{
	bIsFocusable = InArgs._IsFocusable;
	SetCanTick(true);
}

void SZuriWidget::SetInstance(UZuriInstance* InInstance)
{
	if (Instance.Get() != InInstance)
	{
		if (Instance && Pressed.IsSet())
		{
			// The press that came through this widget cannot be let go through it any more.
			Instance->PointerExit(Pressed.GetValue());
		}
		Pressed.Reset();
		Instance.Reset(InInstance);
		// The keys that are down went down in the other instance; so did the controllers come.
		HeldKeys.Reset();
		Gamepads.Reset();
		Brush.SetResourceObject(Instance ? Instance->GetShownTexture() : nullptr);
		Invalidate(EInvalidateWidgetReason::Layout);
	}
}

void SZuriWidget::Tick(const FGeometry& AllottedGeometry, const double InCurrentTime, const float InDeltaTime)
{
	if (!Instance)
	{
		return;
	}

	Instance->Advance(InDeltaTime);
	// (What hears an event may have taken the instance away.)
	if (!Instance)
	{
		return;
	}
	const FVector2f PixelSize = FVector2f(AllottedGeometry.GetLocalSize()) * AllottedGeometry.Scale;
	if (Instance->Render(FMath::RoundToInt32(PixelSize.X), FMath::RoundToInt32(PixelSize.Y)))
	{
		// A resize replaces the texture.
		Brush.SetResourceObject(Instance->GetShownTexture());
		Invalidate(EInvalidateWidgetReason::Paint);
	}
}

int32 SZuriWidget::OnPaint(const FPaintArgs& Args, const FGeometry& AllottedGeometry, const FSlateRect& MyCullingRect, FSlateWindowElementList& OutDrawElements, int32 LayerId, const FWidgetStyle& InWidgetStyle, bool bParentEnabled) const
{
	// A brush without a texture would paint a white box.
	if (Brush.GetResourceObject())
	{
		const ESlateDrawEffect DrawEffects = ShouldBeEnabled(bParentEnabled) ? ESlateDrawEffect::None : ESlateDrawEffect::DisabledEffect;
		FSlateDrawElement::MakeBox(OutDrawElements, LayerId, AllottedGeometry.ToPaintGeometry(), &Brush, DrawEffects, InWidgetStyle.GetColorAndOpacityTint());
	}
	return LayerId;
}

FVector2D SZuriWidget::ComputeDesiredSize(float LayoutScaleMultiplier) const
{
	return Instance ? Instance->GetArtboardSize() : FVector2D::ZeroVector;
}

FVector2D SZuriWidget::ToRenderTarget(const FGeometry& Geometry, const FPointerEvent& Event) const
{
	// The render target covers the widget at layout scale, as sized in Tick.
	return FVector2D(Geometry.AbsoluteToLocal(Event.GetScreenSpacePosition())) * Geometry.Scale;
}

// The runtime follows one pointer and one button, the press's: it is told which pointer and which button each
// event is of, and says whether it took it.
static int32 ButtonOf(const FPointerEvent& Event)
{
	return Event.GetEffectingButton() == EKeys::LeftMouseButton ? 0 : 1;
}

void SZuriWidget::OnMouseEnter(const FGeometry& MyGeometry, const FPointerEvent& MouseEvent)
{
	if (Instance)
	{
		Instance->PointerMove(ToRenderTarget(MyGeometry, MouseEvent), MouseEvent.GetPointerIndex());
	}
}

void SZuriWidget::OnMouseLeave(const FPointerEvent& MouseEvent)
{
	if (Instance)
	{
		Instance->PointerExit(MouseEvent.GetPointerIndex());
	}
}

FReply SZuriWidget::OnMouseMove(const FGeometry& MyGeometry, const FPointerEvent& MouseEvent)
{
	if (Instance)
	{
		Instance->PointerMove(ToRenderTarget(MyGeometry, MouseEvent), MouseEvent.GetPointerIndex());
	}
	return FReply::Unhandled();
}

// Slate tells of every capture that ends, also the one this widget gives back at a release. One that ends while
// the press it was taken for is open was taken away (the window lost the focus, another widget took the capture):
// for the scene the pointer has left.
void SZuriWidget::OnMouseCaptureLost(const FCaptureLostEvent& CaptureLostEvent)
{
	if (Instance && Pressed == CaptureLostEvent.PointerIndex)
	{
		Instance->PointerExit(CaptureLostEvent.PointerIndex);
		Pressed.Reset();
	}
}

// Touches arrive here too: Slate replays a touch no widget handled as the left mouse button.
FReply SZuriWidget::OnMouseButtonDown(const FGeometry& MyGeometry, const FPointerEvent& MouseEvent)
{
	if (!Instance || !Instance->PointerDown(ToRenderTarget(MyGeometry, MouseEvent), MouseEvent.GetPointerIndex(), ButtonOf(MouseEvent)))
	{
		return FReply::Unhandled();
	}
	Pressed = static_cast<int32>(MouseEvent.GetPointerIndex());
	// How far a press may go before it scrolls a Layout: as far as Slate lets one go before it is a drag. That
	// is in pixels of the screen, as the render target is.
	Instance->SetDragThreshold(FSlateApplication::Get().GetDragTriggerDistance());
	FReply Reply = FReply::Handled().CaptureMouse(AsShared());
	if (bIsFocusable)
	{
		Reply.SetUserFocus(AsShared(), EFocusCause::Mouse);
	}
	return Reply;
}

FReply SZuriWidget::OnMouseButtonUp(const FGeometry& MyGeometry, const FPointerEvent& MouseEvent)
{
	if (!Instance || ButtonOf(MouseEvent) != 0)
	{
		return FReply::Unhandled();
	}
	Instance->PointerUp(ToRenderTarget(MyGeometry, MouseEvent), MouseEvent.GetPointerIndex());
	if (Pressed == static_cast<int32>(MouseEvent.GetPointerIndex()))
	{
		Pressed.Reset();
	}
	if (MouseEvent.IsTouchEvent())
	{
		// A lifted finger hovers over nothing.
		Instance->PointerExit(MouseEvent.GetPointerIndex());
	}
	// Whatever the runtime made of the release, this pointer's capture is given back.
	return FReply::Handled().ReleaseMouseCapture();
}

// The wheel scrolls the Layout under the pointer as it scrolls a scroll box: by Slate's scroll amount for each
// notch, which is in Slate units (times the layout scale, pixels of the render target), and sideways with Shift.
// One that moves nothing is left to the widgets around.
FReply SZuriWidget::OnMouseWheel(const FGeometry& MyGeometry, const FPointerEvent& MouseEvent)
{
	const double By = -MouseEvent.GetWheelDelta() * GetGlobalScrollAmount() * MyGeometry.Scale;
	const FVector2D Scroll = MouseEvent.IsShiftDown() ? FVector2D(By, 0.0) : FVector2D(0.0, By);
	return Instance && Instance->Wheel(ToRenderTarget(MyGeometry, MouseEvent), Scroll) ? FReply::Handled() : FReply::Unhandled();
}

bool SZuriWidget::SupportsKeyboardFocus() const
{
	return bIsFocusable;
}

/** The runtime's name, which is the web's KeyboardEvent.key, for a key that types no character; null for the other keys. */
static const TCHAR* NamedKey(const FKey& Key)
{
	static const TMap<FKey, const TCHAR*> Names = {
		{ EKeys::Enter, TEXT("Enter") }, { EKeys::Escape, TEXT("Escape") }, { EKeys::Tab, TEXT("Tab") },
		{ EKeys::Left, TEXT("ArrowLeft") }, { EKeys::Right, TEXT("ArrowRight") }, { EKeys::Up, TEXT("ArrowUp") }, { EKeys::Down, TEXT("ArrowDown") },
		{ EKeys::BackSpace, TEXT("Backspace") }, { EKeys::Delete, TEXT("Delete") }, { EKeys::Home, TEXT("Home") }, { EKeys::End, TEXT("End") },
		{ EKeys::PageUp, TEXT("PageUp") }, { EKeys::PageDown, TEXT("PageDown") },
	};
	return Names.FindRef(Key);
}

// Each handler keeps a key only if the scene reacted to it, so that the others still navigate the UI.
// A held key is sent once: its repeats are not sent, and are the scene's if the first press was.

FReply SZuriWidget::PressKey(const FKey& Key, const FString& Name)
{
	const bool bHandled = Instance && Instance->Key(Name, true);
	HeldKeys.Add(Key, { Name, bHandled });
	return bHandled ? FReply::Handled() : FReply::Unhandled();
}

FReply SZuriWidget::RepeatKey(const FKey& Key) const
{
	const FHeldKey* Held = HeldKeys.Find(Key);
	return Held && Held->bHandled ? FReply::Handled() : FReply::Unhandled();
}

/** Rive's KeyModifiers of a key event: Shift 1, Ctrl 2, Alt 4, Meta (Cmd) 8. */
// ponytail: on a Mac either of Cmd and Ctrl is Meta too (which one Slate calls which is not checked here), so the system's
// key works whichever it reports; read FModifierKeysState's Mac mapping if Ctrl must ever stay Ctrl alone there.
static uint8 Modifiers(const FInputEvent& Event)
{
	const bool bMeta = Event.IsCommandDown() || (PLATFORM_MAC && Event.IsControlDown());
	return (Event.IsShiftDown() ? 1 : 0) | (Event.IsControlDown() ? 2 : 0) | (Event.IsAltDown() ? 4 : 0) | (bMeta ? 8 : 0);
}

/** The system's key: Cmd on a Mac, Ctrl elsewhere. */
static constexpr uint8 SystemKey = PLATFORM_MAC ? 8 : 2;

/** A gamepad key's place among the standard gamepad's buttons (W3C's); -1 for one that is not. */
static int32 GamepadButton(const FKey& Key)
{
	static const TMap<FKey, int32> Buttons = {
		{ EKeys::Gamepad_FaceButton_Bottom, 0 }, { EKeys::Gamepad_FaceButton_Right, 1 }, { EKeys::Gamepad_FaceButton_Left, 2 },
		{ EKeys::Gamepad_FaceButton_Top, 3 }, { EKeys::Gamepad_LeftShoulder, 4 }, { EKeys::Gamepad_RightShoulder, 5 },
		{ EKeys::Gamepad_Special_Left, 8 }, { EKeys::Gamepad_Special_Right, 9 }, { EKeys::Gamepad_LeftThumbstick, 10 },
		{ EKeys::Gamepad_RightThumbstick, 11 }, { EKeys::Gamepad_DPad_Up, 12 }, { EKeys::Gamepad_DPad_Down, 13 },
		{ EKeys::Gamepad_DPad_Left, 14 }, { EKeys::Gamepad_DPad_Right, 15 },
	};
	const int32* Index = Buttons.Find(Key);
	return Index ? *Index : -1;
}

FReply SZuriWidget::Gamepad(int32 User, bool bAxis, int32 Index, float Value, int32 AlsoButton)
{
	if (!Instance)
	{
		return FReply::Unhandled();
	}
	TMap<int32, bool>* Held = Gamepads.Find(User);
	if (!Held)
	{
		TArray<float> Buttons, Axes;
		Buttons.SetNumZeroed(17);
		Axes.SetNumZeroed(6);
		Instance->GamepadConnected(User, true, Buttons, Axes);
		Held = &Gamepads.Add(User);
	}
	// (One at rest that comes to rest is not sent: a button let go after the widget sent it back to rest on a focus
	// lost, or pressed before the widget had the focus, is not let go twice. A button that is the same, AlsoButton,
	// goes in the same update: both are taken in before either is heard.)
	TArray<bool> Axis;
	TArray<int32> Indexes, Codes;
	for (const TPair<bool, int32> Change : { TPair<bool, int32>(bAxis, Index), TPair<bool, int32>(false, AlsoButton) })
	{
		const int32 Code = Change.Key ? -1 - Change.Value : Change.Value;
		if (Change.Value >= 0 && (Value != 0.0f || Held->Contains(Code)))
		{
			Axis.Add(Change.Key);
			Indexes.Add(Change.Value);
			Codes.Add(Code);
		}
	}
	if (Codes.IsEmpty())
	{
		return FReply::Unhandled();
	}
	TArray<float> Values;
	Values.Init(Value, Codes.Num());
	const bool bHeard = Instance->GamepadUpdate(User, Axis, Indexes, Values);
	for (const int32 Code : Codes)
	{
		if (Value != 0.0f)
		{
			Held->Add(Code, bHeard);
		}
		else
		{
			Held->Remove(Code);
		}
	}
	// (What a listener hears, down or up, is the scene's; the rest is Slate's, to move its focus with, as a key none hears.)
	return bHeard ? FReply::Handled() : FReply::Unhandled();
}

FReply SZuriWidget::OnAnalogValueChanged(const FGeometry& MyGeometry, const FAnalogInputEvent& InAnalogInputEvent)
{
	// The sticks across and down (Unreal's up is the W3C's down: turned over), the triggers as buttons 6 and 7.
	const FKey Key = InAnalogInputEvent.GetKey();
	const float Value = InAnalogInputEvent.GetAnalogValue();
	const int32 User = InAnalogInputEvent.GetUserIndex();
	if (Key == EKeys::Gamepad_LeftX || Key == EKeys::Gamepad_RightX)
	{
		return Gamepad(User, true, Key == EKeys::Gamepad_LeftX ? 0 : 2, Value);
	}
	if (Key == EKeys::Gamepad_LeftY || Key == EKeys::Gamepad_RightY)
	{
		return Gamepad(User, true, Key == EKeys::Gamepad_LeftY ? 1 : 3, -Value);
	}
	if (Key == EKeys::Gamepad_LeftTriggerAxis || Key == EKeys::Gamepad_RightTriggerAxis)
	{
		// (And as axes 4 and 5, as Rive's standard gamepad has them too.)
		const bool bLeft = Key == EKeys::Gamepad_LeftTriggerAxis;
		return Gamepad(User, true, bLeft ? 4 : 5, Value, bLeft ? 6 : 7);
	}
	return FReply::Unhandled();
}

FReply SZuriWidget::OnKeyDown(const FGeometry& MyGeometry, const FKeyEvent& InKeyEvent)
{
	// A gamepad's button: the standard gamepad's (pressed: 1), not a key.
	if (const int32 Button = GamepadButton(InKeyEvent.GetKey()); Button >= 0)
	{
		// (Held down it repeats: the scene's where its press was heard.)
		if (InKeyEvent.IsRepeat())
		{
			const TMap<int32, bool>* Held = Gamepads.Find(InKeyEvent.GetUserIndex());
			const bool* bHeard = Held ? Held->Find(Button) : nullptr;
			return Instance && bHeard && *bHeard ? FReply::Handled() : FReply::Unhandled();
		}
		return Gamepad(InKeyEvent.GetUserIndex(), false, Button, 1.0f);
	}
	// A key that types a character is sent by OnKeyChar: the key event does not say which character, with Shift or on another layout.
	const TCHAR* Name = NamedKey(InKeyEvent.GetKey());
	// A TextInput that has the focus takes the keys it edits with first (held down they repeat, as typing does), and the
	// system key's A, C, X and V: all of it selected, a copy, a cut, a paste. What it does not take goes on as any key does.
	if (Instance && Instance->IsTyping())
	{
		const uint8 Mods = Modifiers(InKeyEvent);
		const TCHAR Letter = FChar::ToLower(static_cast<TCHAR>(InKeyEvent.GetCharacter()));
		const FString Edited = Name ? FString(Name) : (Mods & SystemKey) ? FString::Chr(Letter) : FString();
		if (!Edited.IsEmpty() && Instance->EditKey(Edited, Mods, SystemKey))
		{
			return FReply::Handled();
		}
		if ((Mods & SystemKey) && (Letter == 'c' || Letter == 'x'))
		{
			const FString Selected = Instance->GetSelectedText();
			if (!Selected.IsEmpty())
			{
				FPlatformApplicationMisc::ClipboardCopy(*Selected);
				if (Letter == 'x')
				{
					Instance->EditKey(TEXT("Backspace"), 0, SystemKey);
				}
			}
			return FReply::Handled();
		}
		if ((Mods & SystemKey) && Letter == 'v')
		{
			FString Pasted;
			FPlatformApplicationMisc::ClipboardPaste(Pasted);
			Instance->TypeText(Pasted);
			return FReply::Handled();
		}
	}
	PendingKey = Name ? EKeys::Invalid : InKeyEvent.GetKey();
	if (!Name)
	{
		return FReply::Unhandled();
	}
	// Tab moves the scene's focus while it has somewhere to go (objects with a Focus); past the last, Slate moves its own
	// on, whether or not a Listener heard the key.
	if (InKeyEvent.GetKey() == EKeys::Tab && !InKeyEvent.IsRepeat() && Instance)
	{
		PressKey(InKeyEvent.GetKey(), Name);
		return Instance->FocusNext(InKeyEvent.IsShiftDown()) ? FReply::Handled() : FReply::Unhandled();
	}
	return InKeyEvent.IsRepeat() ? RepeatKey(InKeyEvent.GetKey()) : PressKey(InKeyEvent.GetKey(), Name);
}

FReply SZuriWidget::OnKeyChar(const FGeometry& MyGeometry, const FCharacterEvent& InCharacterEvent)
{
	// Enter, Tab and the like arrive here too, as control characters. OnKeyDown has sent those.
	const TCHAR Character = InCharacterEvent.GetCharacter();
	if (FChar::IsControl(Character))
	{
		return FReply::Unhandled();
	}
	// Typed into a TextInput that has the focus (held down, again and again); its key goes on to the key Listeners too,
	// as Rive's. A character past the 16-bit ones comes in two halves: typed when the second does.
	if (Instance && Instance->IsTyping())
	{
		if (Character >= 0xD800 && Character <= 0xDBFF)
		{
			HighSurrogate = Character;
			return FReply::Handled();
		}
		FString Typed;
		if (Character >= 0xDC00 && Character <= 0xDFFF && HighSurrogate)
		{
			Typed.AppendChar(HighSurrogate);
		}
		HighSurrogate = 0;
		Typed.AppendChar(Character);
		if (Instance->TypeText(Typed))
		{
			if (!InCharacterEvent.IsRepeat())
			{
				PressKey(PendingKey, Typed);
			}
			return FReply::Handled();
		}
	}
	return InCharacterEvent.IsRepeat() ? RepeatKey(PendingKey) : PressKey(PendingKey, FString::Chr(Character));
}

FReply SZuriWidget::OnKeyUp(const FGeometry& MyGeometry, const FKeyEvent& InKeyEvent)
{
	if (const int32 Button = GamepadButton(InKeyEvent.GetKey()); Button >= 0)
	{
		return Gamepad(InKeyEvent.GetUserIndex(), false, Button, 0.0f);
	}
	// There is no character event for a key going up, so it is sent with the name it went down with.
	// A key with a name that went down elsewhere, before this widget had the focus, still goes up here.
	FHeldKey Held;
	if (!HeldKeys.RemoveAndCopyValue(InKeyEvent.GetKey(), Held))
	{
		if (const TCHAR* Name = NamedKey(InKeyEvent.GetKey()))
		{
			Held.Name = Name;
		}
	}
	return Instance && !Held.Name.IsEmpty() && Instance->Key(Held.Name, false) ? FReply::Handled() : FReply::Unhandled();
}

void SZuriWidget::OnFocusLost(const FFocusEvent& InFocusEvent)
{
	// The key-up of a key that is still down goes to whoever has the focus then, so the scene is told now.
	for (const TPair<FKey, FHeldKey>& Held : HeldKeys)
	{
		if (Instance)
		{
			Instance->Key(Held.Value.Name, false);
		}
	}
	HeldKeys.Reset();
	// Nor its controllers' buttons and sticks, whose changes go elsewhere now: those away from rest go back to it (the
	// controllers stay), as the keys go up.
	for (TPair<int32, TMap<int32, bool>>& Pad : Gamepads)
	{
		for (const TPair<int32, bool>& Held : Pad.Value)
		{
			if (Instance)
			{
				Instance->GamepadUpdate(Pad.Key, { Held.Key < 0 }, { Held.Key < 0 ? -1 - Held.Key : Held.Key }, { 0.0f });
			}
		}
		Pad.Value.Reset();
	}
	// Nor does the scene keep its focus when another widget has taken Slate's (it does when the window only went to the back).
	if (Instance && InFocusEvent.GetCause() != EFocusCause::WindowActivate)
	{
		Instance->Focus(FString());
	}
}
