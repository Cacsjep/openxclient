using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Threading;
using System.Threading.Tasks;

namespace OpenXClient.Mip
{
    /// <summary>
    /// The IPv4 address of a computer Milestone names by an IPv6 one: Windows is asked for its name and the addresses of that name.
    /// Of several the first that is not self-assigned (169.254). What is found, and that nothing is, is kept for ten minutes.
    /// </summary>
    internal static class Addresses
    {
        private static readonly TimeSpan AllWithin = TimeSpan.FromSeconds(2);
        private static readonly TimeSpan KeptFor = TimeSpan.FromMinutes(10);
        private const int AtMost = 1000;
        private static readonly SemaphoreSlim FourAtOnce = new SemaphoreSlim(4); // a lookup without an answer holds a thread for seconds
        private static readonly ConcurrentDictionary<string, KeyValuePair<DateTime, Task<string>>> Known = new ConcurrentDictionary<string, KeyValuePair<DateTime, Task<string>>>();

        /// <summary>By the address as Milestone wrote it; one that is not found in time is left out, and there the next time.</summary>
        internal static Dictionary<string, string> InIPv4(IEnumerable<string> addresses)
        {
            var now = DateTime.UtcNow;
            foreach (var old in Known.Where(k => now - k.Value.Key > KeptFor).ToList()) Known.TryRemove(old.Key, out _);
            var asked = new Dictionary<string, Task<string>>();
            foreach (var text in addresses.Distinct())
            {
                if (!IPAddress.TryParse(text, out var address) || address.AddressFamily != AddressFamily.InterNetworkV6) continue;
                if (Known.TryGetValue(text, out var known)) { asked[text] = known.Value; continue; }
                if (Known.Count >= AtMost) continue;
                asked[text] = Find(address);
                Known[text] = new KeyValuePair<DateTime, Task<string>>(now, asked[text]);
            }
            Task.WhenAll(asked.Values).Wait(AllWithin);
            return asked.Where(a => a.Value.IsCompleted && a.Value.Result != null).ToDictionary(a => a.Key, a => a.Value.Result);
        }

        private static async Task<string> Find(IPAddress address)
        {
            if (address.IsIPv4MappedToIPv6) return address.MapToIPv4().ToString();
            if (IPAddress.IsLoopback(address)) return IPAddress.Loopback.ToString();
            await FourAtOnce.WaitAsync().ConfigureAwait(false);
            try
            {
                var host = await Dns.GetHostEntryAsync(address).ConfigureAwait(false);
                return host.AddressList.FirstOrDefault(a => a.AddressFamily == AddressFamily.InterNetwork && !a.ToString().StartsWith("169.254."))?.ToString();
            }
            catch (Exception e) when (e is SocketException || e is ArgumentException) { return null; } // it has no name
            finally { FourAtOnce.Release(); }
        }
    }
}
