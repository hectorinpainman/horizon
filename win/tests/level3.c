/* Calls a level-3 API HORIZON does not have yet (DirectDraw): it should
   stop with a clear message naming the function and the level it needs. */
#include <stdio.h>
#include <windows.h>
#include <ddraw.h>
int main(void) {
    printf("asking for DirectDraw\n");
    void *dd = 0;
    HRESULT r = DirectDrawCreate(0, (LPDIRECTDRAW *)&dd, 0);
    printf("not reached %ld\n", r);
    return 0;
}
