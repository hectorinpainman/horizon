#include <windows.h>
#define DIRECTINPUT_VERSION 0x0800
#include <dinput.h>
#include <xinput.h>
#include <stdio.h>
int main(void) {
    IDirectInput8A *di; IDirectInputDevice8A *kb, *ms;
    if (DirectInput8Create(GetModuleHandleA(0), 0x0800, &IID_IDirectInput8A, (void **)&di, 0)) return 1;
    if (di->lpVtbl->CreateDevice(di, &GUID_SysKeyboard, &kb, 0)) return 2;
    if (di->lpVtbl->CreateDevice(di, &GUID_SysMouse, &ms, 0)) return 3;
    kb->lpVtbl->SetDataFormat(kb, &c_dfDIKeyboard); kb->lpVtbl->Acquire(kb);
    ms->lpVtbl->SetDataFormat(ms, &c_dfDIMouse); ms->lpVtbl->Acquire(ms);
    BYTE keys[256]; DIMOUSESTATE m;
    kb->lpVtbl->GetDeviceState(kb, 256, keys);
    ms->lpVtbl->GetDeviceState(ms, sizeof m, &m);
    printf("A %d space %d left %d mouse %ld %ld %d\n", keys[DIK_A] >> 7, keys[DIK_SPACE] >> 7, keys[DIK_LEFT] >> 7, m.lX, m.lY, m.rgbButtons[0] >> 7);
    XINPUT_STATE s;
    for (int i = 0; i < 2; i++) {
        DWORD r = XInputGetState(i, &s);
        if (r) printf("pad %d: not connected\n", i);
        else printf("pad %d: buttons %04x lx %d ly %d rt %d\n", i, s.Gamepad.wButtons, s.Gamepad.sThumbLX, s.Gamepad.sThumbLY, s.Gamepad.bRightTrigger);
    }
    kb->lpVtbl->Release(kb); ms->lpVtbl->Release(ms);
    return 0;
}
