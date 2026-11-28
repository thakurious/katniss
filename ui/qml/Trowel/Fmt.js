.pragma library

// Phase 17.F: dates, durations and counts the way the design system writes them (README → Content and voice).
// Dates: "Today", "Yesterday", "Tomorrow", a weekday within ±6 days ("Fri"), then "27 Nov", then "27 Nov 2025"
// outside the current year; never ISO in rows. Times are 24-hour "14:05". Durations "4 h", "1 h 22 min",
// "45 min", "under a minute". Pure (no QML types), so node can test it.

var MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
var DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]

function two(n) {
  return (n < 10 ? "0" : "") + n
}

// Whole calendar days from `now` to `at` (both unix seconds, local time): -1 is yesterday.
function dayOffset(at, now) {
  var a = new Date(at * 1000)
  var b = new Date(now * 1000)
  var da = new Date(a.getFullYear(), a.getMonth(), a.getDate())
  var db = new Date(b.getFullYear(), b.getMonth(), b.getDate())
  return Math.round((da - db) / 86400000)
}

// The day of a unix time: Today, Yesterday, Fri, 27 Nov, 27 Nov 2025.
function day(at, now) {
  if (!at)
    return ""
  now = now || Date.now() / 1000
  var off = dayOffset(at, now)
  if (off === 0)
    return "Today"
  if (off === -1)
    return "Yesterday"
  if (off === 1)
    return "Tomorrow"
  var d = new Date(at * 1000)
  if (Math.abs(off) <= 6)
    return DAYS[d.getDay()]
  var s = d.getDate() + " " + MONTHS[d.getMonth()]
  return d.getFullYear() === new Date(now * 1000).getFullYear() ? s : s + " " + d.getFullYear()
}

function time(at) {
  var d = new Date(at * 1000)
  return two(d.getHours()) + ":" + two(d.getMinutes())
}

// "Today 14:05", "Fri 09:30", "27 Nov 14:05", "27 Nov 2025".
function dayTime(at, now) {
  if (!at)
    return ""
  now = now || Date.now() / 1000
  var d = day(at, now)
  var sameYear = new Date(at * 1000).getFullYear() === new Date(now * 1000).getFullYear()
  return sameYear ? d + " " + time(at) : d
}

// "under a minute", "45 min", "1 h 22 min", "4 h", "3 days".
function duration(seconds) {
  var s = Math.max(0, Math.round(Number(seconds) || 0))
  if (s < 60)
    return "under a minute"
  var days = Math.floor(s / 86400)
  if (days >= 2)
    return days + " days"
  var h = Math.floor(s / 3600)
  var m = Math.floor(s / 60) % 60
  if (!h)
    return m + " min"
  return m ? h + " h " + m + " min" : h + " h"
}

// "1 time", "12 times", "Never".
function times(n) {
  n = Number(n) || 0
  return n === 0 ? "Never" : (n === 1 ? "Once" : n + " times")
}

// "1 character", "1,204 characters".
function count(n, one, many) {
  n = Number(n) || 0
  var s = String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ",")
  return s + " " + (n === 1 ? one : many)
}

function escapeHtml(t) {
  return String(t).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;")
}
