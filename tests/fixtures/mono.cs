// A small game for tests/mono_live.rs, compiled there with `mcs`.
using System;
using System.Collections.Generic;
using System.Threading;

namespace Arena {
    public class Unit {
        public int health = 100;
        public string name = "unit";
        public virtual void Hurt(int amount, float factor) { health -= (int)(amount * factor); }
    }
    public class Player : Unit {
        public static Player instance;
        public static int coins = 77;
        public static int ticks;
        public const int Limit = 5;
        public float speed = 2.5f;
        public double mana = 40;
        public class Bag { public long gold = 123456789; public int Count() { return 3; } }
        public Bag bag = new Bag();
        [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
        public int Spend(int amount) { coins -= amount; return coins; }
        private static bool Check(string text, List<int> list) { return text != null; }
    }
}
class Program {
    static void Main() {
        Arena.Player.instance = new Arena.Player { name = "hero" };
        Console.WriteLine("ready");
        Console.Out.Flush();
        while (true) {
            Arena.Player.instance.Spend(0);
            // A helper thread that cannot be paused would stop the game here.
            GC.Collect();
            Arena.Player.ticks++;
            Thread.Sleep(5);
        }
    }
}
