using System;
using System.Collections.Generic;
using System.Linq;

namespace StandUp
{
    /// <summary>
    /// Deals the short health sentences shown under the break picture (fact.1 to fact.N in strings.json)
    /// like a shuffled deck: every one shows once, in random order, before any repeats, and the same
    /// one never shows twice in a row, even when the deck is reshuffled.
    /// </summary>
    public sealed class FactDeck
    {
        public const int Count = 10;
        readonly Random _random;
        readonly List<int> _left = new List<int>();
        int _last;

        public FactDeck(Random random) { _random = random; }

        /// <summary>The next sentence's key, such as "fact.7".</summary>
        public string NextKey()
        {
            if (_left.Count == 0)
            {
                _left.AddRange(Enumerable.Range(1, Count).OrderBy(n => _random.Next()));
                if (_left[0] == _last)
                {
                    // The new deck would start with the one just shown: move it to the bottom.
                    _left.RemoveAt(0);
                    _left.Add(_last);
                }
            }
            _last = _left[0];
            _left.RemoveAt(0);
            return "fact." + _last;
        }
    }
}
