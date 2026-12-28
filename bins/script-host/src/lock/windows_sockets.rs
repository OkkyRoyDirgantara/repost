//! Sockets without the network library of Windows, straight from its driver. The library does
//! not even start inside the lock, but its driver can be opened there, so this is what is left
//! for somebody who got machine code to run. For the attacks and for their test only.
//!
//! None of this is documented by Microsoft. The test runs it outside the lock as well, so a
//! version of Windows where it does something else is noticed.

use std::io;
use std::mem::offset_of;
use std::net::SocketAddrV4;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{FILE_OPEN_IF, NtCreateFile};
use windows_sys::Wdk::System::IO::NtDeviceIoControlFile;
use windows_sys::Win32::Foundation::{
    GENERIC_READ, GENERIC_WRITE, NTSTATUS, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError,
    STATUS_PENDING, UNICODE_STRING, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE, SYNCHRONIZE};
use windows_sys::Win32::System::IO::{CancelIoEx, IO_STATUS_BLOCK};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

const BIND: u32 = 0x12003;
const CONNECT: u32 = 0x12007;
const SEND: u32 = 0x1201f;

/// `sockaddr_in`.
#[repr(C)]
struct Address {
    family: u16,
    port: [u8; 2],
    host: [u8; 4],
    zero: [u8; 8],
}

impl Address {
    fn new(address: SocketAddrV4) -> Self {
        Self {
            family: 2,
            port: address.port().to_be_bytes(),
            host: address.ip().octets(),
            zero: [0; 8],
        }
    }
}

/// `FILE_FULL_EA_INFORMATION` with what the driver wants to know about a new socket.
#[repr(C)]
struct New {
    next: u32,
    flags: u8,
    name_len: u8,
    value_len: u16,
    name: [u8; 16],
    /// Flags, group, family, type, protocol, length of the name of a transport.
    value: [u32; 6],
    no_name: [u16; 3],
}

#[repr(C)]
struct Bind {
    share: u32,
    address: Address,
}

#[repr(C)]
struct Connect {
    unused: [usize; 3],
    address: Address,
}

#[repr(C)]
struct Buffer {
    len: u32,
    bytes: *const u8,
}

#[repr(C)]
struct Send {
    buffers: *const Buffer,
    count: u32,
    flags: u32,
    more_flags: u32,
}

fn check(status: NTSTATUS) -> io::Result<()> {
    if status >= 0 {
        return Ok(());
    }
    // SAFETY: a plain call.
    let error = unsafe { RtlNtStatusToDosError(status) };
    Err(io::Error::from_raw_os_error(error.cast_signed()))
}

struct Socket {
    driver: OwnedHandle,
    event: OwnedHandle,
}

impl Socket {
    fn new(is_tcp: bool) -> io::Result<Self> {
        let mut name: Vec<u16> = "\\Device\\Afd\\Endpoint".encode_utf16().collect();
        let bytes = size_of_val(name.as_slice()) as u16;
        let name = UNICODE_STRING {
            Length: bytes,
            MaximumLength: bytes,
            Buffer: name.as_mut_ptr(),
        };
        let place = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            ObjectName: &name,
            Attributes: OBJ_CASE_INSENSITIVE,
            ..OBJECT_ATTRIBUTES::default()
        };
        // Without a connection and in messages, or neither.
        let kind = if is_tcp {
            [0, 0, 2, 1, 6, 0]
        } else {
            [0x11, 0, 2, 2, 17, 0]
        };
        let new = New {
            next: 0,
            flags: 0,
            name_len: 15,
            value_len: 30,
            name: *b"AfdOpenPacketXX\0",
            value: kind,
            no_name: [0; 3],
        };
        let mut handle = null_mut();
        let mut state = IO_STATUS_BLOCK::default();
        // SAFETY: complete structures that live during the call.
        check(unsafe {
            NtCreateFile(
                &mut handle,
                GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE,
                &place,
                &mut state,
                null(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                FILE_OPEN_IF,
                0,
                (&raw const new).cast(),
                (offset_of!(New, value) + 30) as u32,
            )
        })?;
        // SAFETY: just made, and nobody else has it.
        let driver = unsafe { OwnedHandle::from_raw_handle(handle) };
        // SAFETY: no name and no attributes.
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: as above.
        let event = unsafe { OwnedHandle::from_raw_handle(event) };
        Ok(Self { driver, event })
    }

    fn order<T>(&self, code: u32, order: &T, limit: Duration) -> io::Result<()> {
        let mut answer = [0u8; 16];
        let mut state = IO_STATUS_BLOCK::default();
        let driver = self.driver.as_raw_handle();
        // SAFETY: both buffers are as long as said, and nothing returns before the driver has
        // finished with them.
        unsafe {
            let status = NtDeviceIoControlFile(
                driver,
                self.event.as_raw_handle(),
                None,
                null(),
                &mut state,
                code,
                std::ptr::from_ref(order).cast(),
                size_of::<T>() as u32,
                answer.as_mut_ptr().cast(),
                answer.len() as u32,
            );
            if status != STATUS_PENDING {
                return check(status);
            }
            let wait = |ms| WaitForSingleObject(self.event.as_raw_handle(), ms) == WAIT_OBJECT_0;
            if !wait(limit.as_millis() as u32) {
                CancelIoEx(driver, null());
                wait(INFINITE);
                return Err(io::ErrorKind::TimedOut.into());
            }
            check(state.Anonymous.Status)
        }
    }
}

/// Connects and sends one byte.
pub fn send(is_tcp: bool, to: SocketAddrV4, limit: Duration) -> io::Result<()> {
    let socket = Socket::new(is_tcp)?;
    let any = Bind {
        share: 2,
        address: Address::new(SocketAddrV4::new([0, 0, 0, 0].into(), 0)),
    };
    socket.order(BIND, &any, limit)?;
    let peer = Connect {
        unused: [0; 3],
        address: Address::new(to),
    };
    socket.order(CONNECT, &peer, limit)?;
    let buffer = Buffer {
        len: 1,
        bytes: b"x".as_ptr(),
    };
    let one = Send {
        buffers: &buffer,
        count: 1,
        flags: 0,
        more_flags: 0,
    };
    socket.order(SEND, &one, limit)
}
