// «Говорить по нажатию», пока открыта игра: у Electron нет события «клавишу отпустили».
// Программа следит только за одной клавишей, номер которой получила при запуске,
// и пишет 1, когда её зажали, и 0, когда отпустили. Больше она ничего не читает и никуда не шлёт.
using System;
using System.Runtime.InteropServices;
using System.Threading;

static class Ptt
{
    [DllImport("user32.dll")]
    static extern short GetAsyncKeyState(int key);

    static int Main(string[] args)
    {
        int key;
        if (args.Length != 1 || !int.TryParse(args[0], out key) || key < 1 || key > 254) return 2;

        // Когда Vibegram закрывается, ввод кончается — выходим вместе с ним.
        var parent = new Thread(() => { while (Console.In.Read() >= 0) { } Environment.Exit(0); });
        parent.IsBackground = true;
        parent.Start();

        bool held = false;
        while (true)
        {
            bool now = (GetAsyncKeyState(key) & 0x8000) != 0;
            if (now != held)
            {
                held = now;
                Console.Out.WriteLine(held ? "1" : "0");
                Console.Out.Flush();
            }
            Thread.Sleep(30);
        }
    }
}
