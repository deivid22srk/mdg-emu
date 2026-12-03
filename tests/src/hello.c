/* hello.c - PE de teste freestanding (sem CRT). */
typedef void* HANDLE;
typedef unsigned long DWORD;
typedef int BOOL;

HANDLE __stdcall GetStdHandle(DWORD nStdHandle);
BOOL __stdcall WriteFile(HANDLE f, const void* buf, DWORD n, DWORD* written, void* ov);
void __stdcall ExitProcess(unsigned int code);

void start(void) {
    HANDLE out = GetStdHandle((DWORD)-11);
    DWORD written = 0;
    const char msg[] = "hello from x86\r\n";
    WriteFile(out, msg, sizeof(msg) - 1, &written, 0);
    ExitProcess(0);
}
